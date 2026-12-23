// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! The window at the top of the screen: a surface of the layer shell, as the panel of COSMIC is
//! one, with the controls of COSMIC.

use std::cell::RefCell;
use std::sync::LazyLock;
use std::time::{Duration, Instant};

use accesskit::{NodeId, Role};
use cosmic::app::{Core, CosmicFlags, Task};
use cosmic::cctk::wayland_client::protocol::wl_output::WlOutput;
use cosmic::core::Auto;
use cosmic::iced::advanced::widget::operate;
use cosmic::iced::core::event::PlatformSpecific;
use cosmic::iced::core::event::wayland::{self, LayerEvent, OutputEvent, PopupEvent};
use cosmic::iced::core::layout::Limits;
use cosmic::iced::futures::stream;
use cosmic::iced::mouse::ScrollDelta;
use cosmic::iced::platform_specific::runtime::wayland::CornerRadius;
use cosmic::iced::platform_specific::runtime::wayland::layer_surface::{
    IcedMargin, IcedOutput, SctkLayerSurfaceSettings,
};
use cosmic::iced::platform_specific::shell::commands::blur::blur;
use cosmic::iced::platform_specific::shell::commands::corner_radius::corner_radius;
use cosmic::iced::platform_specific::shell::commands::layer_surface::{
    Anchor, KeyboardInteractivity, Layer, destroy_layer_surface, get_layer_surface, set_anchor, set_exclusive_zone,
    set_keyboard_interactivity, set_layer, set_margin, set_size,
};
use cosmic::iced::task::Handle;
use cosmic::iced::{
    self, Alignment, Event, Length, Point, Rectangle, Size, Subscription, event, keyboard, mouse, window,
};
use cosmic::widget::color_picker::{ColorPickerModel, ColorPickerUpdate};
use cosmic::widget::segmented_button::{Entity, ReorderEvent};
use cosmic::widget::{self, button};
use cosmic::{Application, ApplicationExt, Element, dbus_activation, surface, theme};
use kudari_core::app::{App, Effect, TerminalCommand};
use kudari_core::dialogs::{Dialog, Dialogs, Welcome, action_title};
use kudari_core::driver;
use kudari_core::finder::{Finder, Switch};
use kudari_core::i18n::tr;
use kudari_core::runner::{Runner, listen};
use kudari_core::sessions::{SessionId, TerminalId};
use kudari_core::settings::Settings;
use kudari_core::shortcuts;
use kudari_core::start::Start;
use kudari_core::surface::{Surface, Way};
use kudari_core::{menus, services};
use serde_json::Value;

use crate::bar::{Bar, Which};
use crate::frame::Frame;
use crate::grip::Grip;
use crate::menu::{Menu, Opener, Pick, Place, Popup};
use crate::post::{self, Mail, Output};
use crate::print;
use crate::reader::{Places, Reader, Scene, Survey};
use crate::services::{AGENTS, BOARD, Cosmic, DESKTOP, flush_settings};
use crate::settings::{self, Settings as Pages};
use crate::terminals::{Look, Terminals, View};
use crate::{bar, dialogs, finder};

/// The name of a screen, with its width and height.
pub type Screen = (String, (i32, i32));

#[derive(Clone, Debug)]
pub enum Message {
    /// Other threads sent something.
    Mail,
    /// Titles and monitors may have changed, and [`Look`] did not find the terminals.
    Poll,
    /// The app has something for the window to do.
    Effects,
    /// What a screen is like now; nothing for one that is gone.
    Screen(WlOutput, Option<Screen>),
    Focus(window::Id, bool),
    /// COSMIC closed the window.
    Closed(window::Id),
    /// The answer to the dialog that shows.
    Answer(bool),
    /// What the user typed into its field.
    Typed(String),
    /// The keys that the user pressed for the shortcut of the welcome.
    Keys(window::Id, String),
    /// The welcome waits for keys, or no longer.
    Record,
    /// What the user wants of the start with the session.
    Autostart(bool),
    /// Whether the first start takes over the settings of Yakuake.
    Import(bool),
    Color(ColorPickerUpdate),
    /// Something of the window with the settings.
    Settings(settings::Message),
    /// The theme of COSMIC changed.
    Theme,
    Escape(window::Id),
    Return(window::Id),
    /// A menu closed a while ago.
    Settled(window::Id, u32),
    /// The window is about to show a frame, while a menu goes.
    Frame(window::Id),
    /// Something of a menu that is a window of its own.
    Surface(surface::Action<Message>),
    /// Such a window has the keyboard, or COSMIC closed it.
    Popup(window::Id, bool),
    OpenMenu(Which, Point),
    /// The menu for new sessions, at the pointer.
    Sessions,
    TerminalMenu(Point),
    /// Files were dropped on a terminal, and this menu asks what to do with them.
    DropMenu(Point, Value),
    TabMenu(Entity),
    Pick(Pick),
    Action(&'static str),
    KeepOpen(bool),
    /// Ends the access of the AI agents.
    Revoke,
    /// What a screen reader does: brings a tab to the front, opens a menu or picks from it.
    Raise(Entity),
    OpenMenuAt(Which),
    Picks(Pick),
    /// The text of the terminals changed, for screen readers.
    Read,
    /// The keyboard may be at another control.
    Look,
    /// Where the controls of a window are.
    Places(window::Id, Places),
    /// The user holds the lower edge of the window, and drags it to there.
    Grip(Option<f32>),
    GripLeft,
    Select(Entity),
    /// The left button went up over the tabs.
    Clicked,
    Close(Entity),
    Move(ReorderEvent),
    Scroll(ScrollDelta),
    Retry(TerminalId),
    /// The search has the keyboard, or the terminals have it back.
    Searching(bool),
    SearchText(String),
    Submit,
    Find(Way),
    Switch(Switch),
    CloseSearch,
}

/// What COSMIC takes at most to give the keyboard on after a menu. Where the window had it already,
/// as while a menu has another one open, nothing tells.
const SETTLE: Duration = Duration::from_secs(1);

/// The frames after which COSMIC knows that the window asks for the keyboard: the one that may be
/// on its way already, and the one with the request.
const ASKED: u8 = 2;

/// The menus, each a window of its own with the keyboard.
#[derive(Default)]
struct Menus {
    /// The first one, and those that opened from it.
    shown: Vec<window::Id>,
    /// One is on its way to the screen.
    coming: bool,
    /// The last one closed, and the keyboard is on its way back.
    leaving: bool,
    /// The one that goes as soon as COSMIC knows that the window asks for the keyboard, and the
    /// frames of the window since it asked.
    going: Option<(window::Id, u8)>,
    /// Counts what the window asked for, so that the end of an earlier wait changes nothing.
    turn: u32,
    /// The one that closed last, of which COSMIC may still tell.
    gone: Option<window::Id>,
    /// What a screen reader picked from the one that comes, whose window nobody knows yet.
    picked: Option<Pick>,
}

impl Menus {
    fn are_open(&self) -> bool {
        self.coming || !self.shown.is_empty()
    }
}

/// How Kudari was started, as the toolkit passes it on to one that runs already.
#[derive(Clone, Debug)]
pub struct Flags(pub Start);

impl CosmicFlags for Flags {
    type SubCommand = String;
    type Args = Vec<String>;

    fn action(&self) -> Option<&String> {
        self.0.argument()
    }
}

/// The window as it is open.
struct Open {
    id: window::Id,
    screen: String,
    placement: Placement,
    blur: Blur,
    /// The radius of its lower corners, as COSMIC knows it.
    radius: u32,
    reader: Reader,
}

/// What the window blurs of that which shines through it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Blur {
    #[default]
    Nothing,
    /// Only below the terminals: the search and the tabs are as translucent as the theme has it,
    /// whatever the settings say about the terminals.
    Below(i32),
    Everything,
}

impl Blur {
    fn new(terminals: bool, theme: bool, height: i32) -> Self {
        match (terminals, theme) {
            (true, _) => Self::Everything,
            (false, true) => Self::Below(height),
            (false, false) => Self::Nothing,
        }
    }

    /// The part of the window, which COSMIC cuts at its edges.
    fn area(self) -> Option<Vec<Rectangle>> {
        let top = match self {
            Self::Nothing => return None,
            Self::Below(top) => top as f32,
            Self::Everything => 0.0,
        };
        let size = Size::new(ENDLESS, ENDLESS);
        Some(vec![Rectangle::new(Point::new(0.0, top), size)])
    }
}

/// More than any screen has, and few enough for the sums of COSMIC.
const ENDLESS: f32 = 65_536.0;

pub struct Kudari {
    core: Core,
    terminals: RefCell<Terminals>,
    /// The screens, the first one first.
    screens: Vec<(WlOutput, Screen)>,
    window: Option<Open>,
    dialogs: Dialogs,
    /// The colors to choose from, while a dialog asks for one.
    picker: Option<ColorPickerModel>,
    bar: Bar,
    popup: Popup,
    /// The button whose menu showed last.
    opened: Option<Which>,
    menus: Menus,
    /// The window with the settings, while it is open.
    settings: Option<Pages>,
    /// Those that go as soon as COSMIC knows that this window asks for the keyboard, and the frames
    /// of this one since it asked.
    closing: Option<(Pages, u8)>,
    /// How many dialogs of COSMIC ask for a file or a printer.
    files: usize,
    /// An AI agent may use Kudari.
    agents: bool,
    /// The height in percent while the user drags the lower edge, which goes into the settings once
    /// they let go.
    dragged: Option<i32>,
    search: Option<Finder>,
    /// The search has the keyboard, not the terminals.
    searching: bool,
    /// How often [`Look`] comes, and what ends that.
    clock: Option<(Duration, Handle)>,
    /// When Kudari started.
    since: Instant,
}

/// Where the window goes on its screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Placement {
    anchor: Anchor,
    left: i32,
    /// Nothing for as much as there is.
    size: (Option<u32>, Option<u32>),
    /// Over the panels as well.
    covers_panels: bool,
}

impl Placement {
    /// The place that the settings give the window on a screen of `width` and `height`, of which it
    /// takes `tall` percent.
    fn new(settings: &Settings, tall: i32, fullscreen: bool, area: (i32, i32)) -> Self {
        let (left, width, height) = settings.place(tall, area);
        let side = |length: i32, percent: i32| (!fullscreen && percent < 100).then_some(length.unsigned_abs());
        let size = (side(width, settings.width), side(height, tall));
        let mut anchor = Anchor::TOP | Anchor::LEFT;
        // Between both edges, the panels on the way leave less.
        if size.0.is_none() {
            anchor |= Anchor::RIGHT;
        }
        if size.1.is_none() {
            anchor |= Anchor::BOTTOM;
        }
        Self {
            anchor,
            left: size.0.map_or(0, |_| left),
            size,
            covers_panels: fullscreen,
        }
    }

    fn zone(self) -> i32 {
        if self.covers_panels { -1 } else { 0 }
    }

    fn margin(self) -> IcedMargin {
        IcedMargin {
            left: self.left,
            ..IcedMargin::default()
        }
    }
}

impl Kudari {
    /// The screen that the window belongs on, with its size, once there is one.
    fn screen(&self) -> Option<(WlOutput, String, (i32, i32))> {
        let terminals = self.terminals.borrow();
        let runner = &terminals.surface.runner;
        let find = |wanted: &str| self.screens.iter().find(|(_, (name, _))| name == wanted);
        // An open window stays where it is, whichever screen is in use meanwhile.
        let stays = self.window.as_ref().filter(|_| runner.settings().screen == 0);
        let (output, (name, size)) = stays.and_then(|open| find(&open.screen)).or_else(|| {
            let area = services::work_area(runner.front(), runner.settings().screen);
            find(&area.output)
        })?;
        Some((output.clone(), name.clone(), *size))
    }

    /// Opens, closes or moves the window, so that it is as the app wants it.
    fn place(&mut self) -> Task<Message> {
        let wanted = self.terminals.borrow().surface.runner.app().window_visible();
        let Some((output, screen, size)) = self.screen().filter(|_| wanted) else {
            return self.close();
        };
        let placement = {
            let terminals = self.terminals.borrow();
            let runner = &terminals.surface.runner;
            let height = self.dragged.unwrap_or(runner.settings().height);
            Placement::new(runner.settings(), height, runner.app().fullscreen(), size)
        };
        match &mut self.window {
            Some(open) if open.screen == screen => {
                let before = std::mem::replace(&mut open.placement, placement);
                if before == placement {
                    return Task::none();
                }
                let margin = placement.margin();
                Task::batch([
                    set_anchor(open.id, placement.anchor),
                    set_exclusive_zone(open.id, placement.zone()),
                    set_margin(open.id, margin.top, margin.right, margin.bottom, margin.left),
                    set_size(open.id, placement.size.0, placement.size.1),
                ])
            }
            _ => Task::batch([self.close(), self.open(output, screen, placement)]),
        }
    }

    fn open(&mut self, output: WlOutput, screen: String, placement: Placement) -> Task<Message> {
        // A program may have copied something while there was no window, which can be long ago. By
        // now, the user may have copied something else.
        let _ = BOARD.take();
        let mut terminals = self.terminals.borrow_mut();
        if terminals.theme_changed() {
            // While there was no window, so its first frame has the new colors already.
            terminals.surface.runner.theme_changed();
        }
        drop(terminals);
        let id = window::Id::unique();
        self.window = Some(Open {
            id,
            screen,
            placement,
            blur: Blur::Nothing,
            radius: 0,
            reader: Reader::new(id),
        });
        get_layer_surface(SctkLayerSurfaceSettings {
            id,
            // Whatever is open. Others may have it once the window got it.
            keyboard_interactivity: KeyboardInteractivity::Exclusive,
            layer: self.layer(),
            anchor: placement.anchor,
            output: IcedOutput::Output(output),
            namespace: "kudari".to_owned(),
            margin: placement.margin(),
            size: Some(placement.size),
            exclusive_zone: placement.zone(),
            size_limits: Limits::NONE,
            ..SctkLayerSurfaceSettings::default()
        })
    }

    /// Over the windows of others, but below that with the settings.
    fn layer(&self) -> Layer {
        if self.has_windows() { Layer::Bottom } else { Layer::Top }
    }

    /// Windows of their own are open for the user, above this one.
    fn has_windows(&self) -> bool {
        self.settings.is_some() || self.files > 0
    }

    /// Makes room for a window that opens for the user.
    fn step_back(&self) -> Task<Message> {
        self.window.as_ref().map_or_else(Task::none, |open| {
            Task::batch([
                set_layer(open.id, self.layer()),
                set_keyboard_interactivity(open.id, KeyboardInteractivity::OnDemand),
            ])
        })
    }

    /// Such a window closed: back over the others, with the keyboard, unless one is left.
    fn step_forward(&mut self) -> Task<Message> {
        let back = self.window.as_ref().map(|open| open.id).filter(|_| !self.has_windows());
        let back = back.map(|id| set_layer(id, self.layer()).chain(self.regain(id)));
        self.menus_changed();
        back.unwrap_or_else(Task::none)
    }

    /// Asks for a file for the output of a terminal, in a dialog of COSMIC.
    fn ask_file(&mut self, action: &str, output: Output) -> Task<Message> {
        let folder = App::folder_of(output.terminal, &driver::Terminals { has_focus: false });
        DESKTOP.save_file(action_title(action), "output.txt".to_owned(), folder, move |file| {
            post::send(Mail::File(output, file));
        });
        self.files += 1;
        self.menus_changed();
        self.step_back()
    }

    /// Asks for a printer for the output of a terminal, in a dialog of the desktop.
    fn print(&mut self, terminal: TerminalId) -> Task<Message> {
        let Some(backend) = kudari_core::terminal::backend(terminal) else {
            return Task::none();
        };
        let text = backend.full_text();
        // As on the other desktops, in their font for text with a fixed width.
        let family = theme::active().cosmic().mono_font.family.clone();
        DESKTOP.print(
            action_title("file_print"),
            move |paper| print::pages(&text, &family, &paper),
            || post::send(Mail::Printed),
        );
        self.files += 1;
        self.menus_changed();
        self.step_back()
    }

    fn close(&mut self) -> Task<Message> {
        let Some(open) = self.window.take() else {
            return Task::none();
        };
        self.gone();
        Task::batch([self.settings_go(), destroy_layer_surface(open.id)])
    }

    /// Tells COSMIC what of the window is round, and blurs what the settings and the theme want
    /// blurred.
    fn shape(&mut self) -> Task<Message> {
        let terminals = self.terminals.borrow();
        let wanted = terminals.surface.runner.front().blur.get();
        let wanted = Blur::new(wanted, theme::active().transparent, terminals.height);
        let radius = bar::radius(terminals.surface.runner.app().fullscreen()) as u32;
        let mut tasks: Vec<_> = self.settings.iter_mut().map(Pages::shape).collect();
        let Some(open) = &mut self.window else {
            return Task::batch(tasks);
        };
        if std::mem::replace(&mut open.radius, radius) != radius {
            let corners = CornerRadius {
                bottom_left: radius,
                bottom_right: radius,
                ..CornerRadius::default()
            };
            tasks.push(corner_radius(open.id, Some(corners)).discard());
        }
        if std::mem::replace(&mut open.blur, wanted) != wanted {
            tasks.push(blur(open.id, wanted.area()).discard());
        }
        Task::batch(tasks)
    }

    fn is_window(&self, id: window::Id) -> bool {
        self.window.as_ref().is_some_and(|open| open.id == id)
    }

    /// The height of the window.
    fn height(&self) -> f32 {
        let height = self.window.as_ref().and_then(|open| open.placement.size.1);
        height.map_or(self.most() as f32, |height| height as f32)
    }

    /// The height of the screen that the window is on.
    fn most(&self) -> i32 {
        let screen = self.window.as_ref().and_then(|open| {
            let mut screens = self.screens.iter();
            screens.find(|(_, (name, _))| *name == open.screen)
        });
        screen.map_or(0, |(_, (_, (_, height)))| *height)
    }

    /// The user drags the lower edge to `bottom`, or just took it.
    fn drag(&mut self, bottom: Option<f32>) -> Task<Message> {
        self.terminals.borrow_mut().surface.drag_edge(true);
        let Some(bottom) = bottom else {
            return Task::none();
        };
        self.dragged = Some(Settings::height_to(bottom.into(), self.most()));
        self.place()
    }

    /// The user let go of it.
    fn let_go(&mut self) {
        let mut terminals = self.terminals.borrow_mut();
        if let Some(height) = self.dragged.take() {
            terminals.surface.runner.set_height(height);
        }
        terminals.surface.drag_edge(false);
    }

    /// The window is gone, and its menus with it.
    fn gone(&mut self) {
        self.menus = Menus::default();
        self.dragged = None;
        self.terminals.borrow_mut().surface.drag_edge(false);
        self.terminals.borrow_mut().focus(false);
        self.menus_changed();
    }

    /// The window stays open while a menu or a dialog has the keyboard.
    fn menus_changed(&mut self) {
        let menu = self.menus.are_open();
        if !menu {
            self.opened = None;
        }
        let open = menu || self.menus.leaving || self.dialogs.front().is_some() || self.has_windows();
        let runner = &mut self.terminals.borrow_mut().surface.runner;
        runner.set_dialog(open);
        // The dialogs are in the window, so nothing of the focus moves as they close.
        if !open && runner.front().focus.get() {
            runner.focus_is_back();
        }
    }

    /// Kudari closes a menu of its own. COSMIC then gives the keyboard to nobody, though the
    /// click or the key was for the menu, so the window asks for it.
    fn menu_closes(&mut self, menu: window::Id) -> Task<Message> {
        self.menus.gone = Some(menu);
        if self
            .menus
            .shown
            .first()
            .map_or(!self.menus.coming, |first| *first != menu)
        {
            self.menus.shown.retain(|known| *known != menu);
            return close_menu(menu);
        }
        // Those that opened from it go along.
        self.menus.shown.clear();
        self.menus.coming = false;
        self.menus.picked = None;
        let Some(open) = &self.window else {
            return close_menu(menu);
        };
        if self.settings.as_ref().is_some_and(|settings| !settings.is_open) {
            // It opened them, and they get the keyboard.
            return close_menu(menu);
        }
        let id = open.id;
        // It stays for two frames. Where no other window is open, COSMIC gives the keyboard to nobody
        // once a menu is gone, and then takes no request any more.
        self.menus.going = Some((menu, 0));
        self.regain(id)
    }

    /// Closes the menu that waited for the keyboard to have a new place.
    fn menu_goes(&mut self) -> Task<Message> {
        self.menus
            .going
            .take()
            .map_or_else(Task::none, |(menu, _)| close_menu(menu))
    }

    /// Asks COSMIC for the keyboard, and lets others have it once the window got it.
    fn regain(&mut self, id: window::Id) -> Task<Message> {
        self.menus.leaving = true;
        self.menus.turn = self.menus.turn.wrapping_add(1);
        let turn = self.menus.turn;
        let settled = Task::future(async move {
            tokio::time::sleep(SETTLE).await;
            cosmic::Action::App(Message::Settled(id, turn))
        });
        Task::batch([
            set_keyboard_interactivity(id, KeyboardInteractivity::Exclusive),
            settled,
        ])
    }

    /// The window has the keyboard, and lets others have it from here on.
    fn focused(&mut self, id: window::Id) -> Task<Message> {
        self.menus.leaving = false;
        self.menus_changed();
        set_keyboard_interactivity(id, KeyboardInteractivity::OnDemand)
    }

    fn open_menu(&mut self, place: Place, menu: impl FnOnce(&mut Surface<Cosmic>) -> Value) {
        let menu = menu(&mut self.terminals.borrow_mut().surface);
        self.popup.open(Menu::new(&menu), None, place);
    }

    fn open_tab_menu(&mut self, place: Place, session: SessionId) {
        let menu = self.terminals.borrow_mut().surface.runner.tab_menu(session);
        self.popup.open(Menu::new(&menu), Some(session), place);
    }

    fn pick(&mut self, pick: Pick) -> Task<Message> {
        let dialog = self.popup.menu.entry(pick).and_then(|entry| {
            let mut terminals = self.terminals.borrow_mut();
            terminals.surface.runner.pick(entry, self.popup.tab)
        });
        dialog.map_or_else(Task::none, |dialog| self.ask(dialog))
    }

    fn ask(&mut self, dialog: Dialog) -> Task<Message> {
        let mut terminals = self.terminals.borrow_mut();
        let runner = &mut terminals.surface.runner;
        self.dialogs.open(runner, dialog);
        // It is in the window, which the menu of the tray leaves closed.
        if !runner.app().window_visible() {
            runner.toggle_window();
        }
        drop(terminals);
        self.show_dialog()
    }

    /// Prepares the dialog that shows now.
    fn show_dialog(&mut self) -> Task<Message> {
        let dialog = self.dialogs.front();
        self.core.set_keyboard_nav(dialog.is_some());
        self.picker = dialog.and_then(dialogs::picker);
        match dialog {
            Some(Dialog::Rename(..) | Dialog::History(..)) => dialogs::focus(),
            _ => Task::none(),
        }
    }

    /// Opens the settings on a page, above the window. Those that are open already may lie below
    /// other windows, and COSMIC lets no program raise its own, so they open anew.
    fn open_settings(&mut self, page: Option<&str>) -> Task<Message> {
        let mut terminals = self.terminals.borrow_mut();
        let before = self.settings.take().map_or_else(Task::none, |mut settings| {
            settings.ends(&mut terminals.surface);
            window::close(settings.id)
        });
        let (settings, opens) = Pages::open(page, &terminals.surface);
        drop(terminals);
        let title = self.set_window_title(settings::window_title(), settings.id);
        self.settings = Some(settings);
        self.menus.leaving = false;
        self.menus_changed();
        let below = self.step_back();
        Task::batch([before, below.chain(Task::batch([title, opens]))])
    }

    /// Does something in the window with the settings, if it is open.
    fn change_settings(&mut self, message: settings::Message) -> Task<Message> {
        let Some(mut settings) = self.settings.take() else {
            return Task::none();
        };
        let mut terminals = self.terminals.borrow_mut();
        if !settings.closes(&message) {
            let task = settings.update(message, &mut terminals.surface);
            drop(terminals);
            self.settings = Some(settings);
            return task;
        }
        settings.ends(&mut terminals.surface);
        drop(terminals);
        let before = self.settings_go();
        // As with a menu: once their window is gone, COSMIC gives the keyboard to nobody, and may
        // miss a request that comes later.
        self.closing = Some((settings, 0));
        let asks = self.step_forward();
        let waits = self.window.is_some() && !self.has_windows();
        let closes = if waits { Task::none() } else { self.settings_go() };
        Task::batch([before, asks, closes])
    }

    /// Closes the settings that waited for the keyboard to have a new place.
    fn settings_go(&mut self) -> Task<Message> {
        self.closing
            .take()
            .map_or_else(Task::none, |(settings, _)| window::close(settings.id))
    }

    fn search(&mut self, terminal: TerminalId) -> Task<Message> {
        self.search.get_or_insert_with(|| Finder::new(terminal));
        self.searching = true;
        finder::focus()
    }

    fn close_search(&mut self) {
        self.searching = false;
        if let Some(search) = self.search.take() {
            self.terminals.borrow_mut().surface.end_search(search.terminal);
        }
    }

    /// Does something with the search, if it is open.
    fn with_search(&mut self, action: impl FnOnce(&mut Finder, &mut Surface<Cosmic>)) {
        if let Some(search) = &mut self.search {
            action(search, &mut self.terminals.borrow_mut().surface);
        }
    }

    /// The icon in the tray has the menu of the window, with its states.
    fn tray(&self) {
        let runner = &self.terminals.borrow().surface.runner;
        if runner.settings().show_systray_icon {
            DESKTOP.set_menu(runner.main_menu());
        }
    }

    /// The tabs, their states or the terminal in front changed.
    fn arranged(&mut self) {
        self.tray();
        let mut terminals = self.terminals.borrow_mut();
        self.bar.update(&mut terminals.surface.runner);
        let active = terminals.surface.active();
        drop(terminals);
        if self
            .search
            .as_ref()
            .is_some_and(|search| Some(search.terminal) != active)
        {
            self.close_search();
        }
    }

    /// Keeps [`Look`] coming as often as the app wants it now.
    fn wind(&mut self) -> Task<Message> {
        let interval = self.terminals.borrow().surface.runner.poll_interval();
        if self.clock.as_ref().is_some_and(|(before, _)| *before == interval) {
            return Task::none();
        }
        let ticks = stream::unfold((), move |()| async move {
            tokio::time::sleep(interval).await;
            Some(((), ()))
        });
        let (task, handle) = iced::Task::stream(ticks)
            .then(|()| operate(Look::default()).map(cosmic::Action::App))
            .abortable();
        if let Some((_, before)) = self.clock.replace((interval, handle)) {
            before.abort();
        }
        task
    }

    /// Does what the app left to the window.
    fn effects(&mut self) -> Task<Message> {
        let mut tasks = Vec::new();
        let mut arranged = false;
        loop {
            let effects = self.terminals.borrow_mut().effects();
            if effects.is_empty() {
                break;
            }
            for effect in effects {
                arranged |= matches!(
                    effect,
                    Effect::Publish | Effect::PublishSettings | Effect::UpdateActions | Effect::Focus(_)
                );
                tasks.push(self.effect(effect));
            }
        }
        if arranged {
            self.arranged();
        }
        Task::batch(tasks)
    }

    fn effect(&mut self, effect: Effect) -> Task<Message> {
        match effect {
            Effect::WindowVisible(visible) => {
                let task = self.place();
                if visible {
                    self.terminals.borrow_mut().surface.runner.after_show();
                }
                task
            }
            Effect::OpenSettings(page) => self.open_settings(page),
            Effect::PublishSettings | Effect::UpdateWorkArea | Effect::Fullscreen(_) => {
                if let Some(settings) = &mut self.settings {
                    settings.refresh(&self.terminals.borrow().surface);
                }
                self.place()
            }
            Effect::Refocus => self.window.as_ref().map_or_else(Task::none, |open| {
                set_keyboard_interactivity(open.id, KeyboardInteractivity::Exclusive)
            }),
            Effect::Ask(question) => self.ask(Dialog::Question(question)),
            Effect::RenameTab(session) => self.rename(session),
            Effect::AskAgent(agent) => {
                AGENTS.find(agent, |agent, caller| post::send(Mail::Asks(agent, caller)));
                Task::none()
            }
            Effect::CloseAgentQuestion => {
                let mut terminals = self.terminals.borrow_mut();
                self.dialogs.withdraw_agent(&mut terminals.surface.runner);
                drop(terminals);
                self.menus_changed();
                self.show_dialog()
            }
            Effect::AgentAccess(access) => {
                self.agents = access;
                Task::none()
            }
            Effect::FirstRun => {
                let welcome = Welcome::new(self.terminals.borrow().surface.runner.front());
                self.ask(Dialog::Welcome(welcome))
            }
            Effect::Terminal {
                terminal,
                command: TerminalCommand::AdjustHistory,
            } => self.ask(Dialog::history(terminal)),
            Effect::Terminal {
                terminal,
                command: TerminalCommand::SaveOutput,
            } => self.ask_file(
                "file_save_as",
                Output {
                    terminal,
                    onwards: false,
                },
            ),
            Effect::Terminal {
                terminal,
                command: TerminalCommand::AutoSave(true),
            } => self.ask_file(
                "auto-save",
                Output {
                    terminal,
                    onwards: true,
                },
            ),
            Effect::Terminal {
                terminal,
                command: TerminalCommand::Print,
            } => self.print(terminal),
            Effect::TerminalAction { terminal, action } => match action.as_str() {
                "edit_find" => self.search(terminal),
                "edit_find_next" | "edit_find_prev" if self.search.is_none() => self.search(terminal),
                "edit_find_next" | "edit_find_prev" => {
                    let way = if action == "edit_find_next" {
                        Way::Forwards
                    } else {
                        Way::Backwards
                    };
                    self.with_search(|search, surface| search.find(surface, way));
                    Task::none()
                }
                _ => Task::none(),
            },
            Effect::OpenMenu => {
                self.open_menu(Place::Bar { right: true }, |surface| surface.runner.main_menu());
                Task::none()
            }
            Effect::OpenTabMenu(session) => {
                self.open_tab_menu(Place::Bar { right: false }, session);
                Task::none()
            }
            Effect::Quit => {
                if let Some(settings) = &mut self.settings {
                    settings.ends(&mut self.terminals.borrow_mut().surface);
                }
                flush_settings();
                // Not `iced::exit`: the toolkit then closes the connection to the desktop while
                // its thread for Wayland still lets go of what it has there, and that crashes now
                // and then. The desktop and the shells notice the end of the process by themselves.
                std::process::exit(0)
            }
            // The dialogs for files and the rest of the desktop are not here
            // yet, and the terminals did their part.
            _ => Task::none(),
        }
    }

    fn answer(&mut self, accepted: bool) -> Task<Message> {
        if self.dialogs.front().is_none() {
            return Task::none();
        }
        if let Some((picker, dialog)) = self.picker.as_mut().zip(self.dialogs.front_mut()) {
            dialogs::picked(dialog, picker);
        }
        let mut terminals = self.terminals.borrow_mut();
        self.dialogs.answer(&mut terminals.surface.runner, accepted);
        drop(terminals);
        self.menus_changed();
        self.show_dialog()
    }

    /// What screen readers know of the window, and what it has inside.
    fn scene<'a>(&self, places: &'a Places) -> (Scene<'a>, Vec<NodeId>) {
        let mut scene = Scene::new(places);
        let mut parts = Vec::new();
        let terminals = self.terminals.borrow();
        let surface = &terminals.surface;
        let tabs = surface.model().map_or_default(|model| model.tabs.as_slice());
        let title = tabs.iter().find(|tab| tab.selected).map(|tab| tab.title.clone());
        for terminal in surface.shown() {
            if let Some(reading) = surface.reading(terminal) {
                let node = scene.terminal(terminal, title.clone().unwrap_or_default(), &reading);
                if surface.active() == Some(terminal) {
                    if self.searching || self.dialogs.front().is_some() {
                        scene.focus(node);
                    } else {
                        scene.hold(node);
                    }
                }
                parts.push(node);
            }
        }
        if let Some((terminal, reason)) = surface.active().zip(surface.failed()) {
            let text = format!("{}\n{reason}", tr("@info", "The shell could not start."));
            parts.push(scene.add("failed", Role::Alert, text));
            parts.push(scene.button("retry", tr("@action:button", "Try Again"), Message::Retry(terminal)));
        }
        if let Some(search) = &self.search {
            parts.push(finder::scene(&mut scene, search));
        }
        parts.push(self.bar.scene(&mut scene, &surface.runner, self.agents));
        if self.menus.are_open() {
            parts.push(self.popup.menu.scene(&mut scene));
        }
        if let Some(dialog) = self.dialogs.front() {
            parts.push(dialogs::scene(&mut scene, dialog, self.picker.as_ref()));
        }
        (scene, parts)
    }

    /// Tells screen readers what changed, if one listens.
    fn tell(&mut self, looks: bool) -> Task<Message> {
        let mut tasks = Vec::new();
        let look = |id| operate(Survey::new(id)).map(cosmic::Action::App);
        let listens = self.window.as_ref().is_some_and(|open| open.reader.listens());
        let mut terminals = self.terminals.borrow_mut();
        // The toolkit tells of the sizes of the other windows only.
        let looks = std::mem::take(&mut terminals.resized) || looks;
        if terminals.surface.listens() != listens {
            terminals.surface.listen(listens);
        }
        let said = terminals.surface.heard(Instant::now());
        drop(terminals);
        let places = self.window.as_ref().map(|open| open.reader.places());
        if let Some(places) = places.filter(|_| listens) {
            let scene = self.scene(&places);
            let focused = self.menus.are_open() || self.terminals.borrow().surface.runner.front().focus.get();
            if let Some(open) = &mut self.window {
                open.reader.focus(focused);
                if open.reader.show("Kudari".to_owned(), scene, said) || looks {
                    tasks.push(look(open.id));
                }
            }
        }
        if let Some(settings) = &mut self.settings {
            let terminals = self.terminals.borrow();
            if settings.tell(terminals.surface.runner.front()) || (looks && settings.reader.listens()) {
                tasks.push(look(settings.id));
            }
        }
        Task::batch(tasks)
    }

    /// The connection of a window to the screen readers.
    fn reader(&mut self, id: window::Id) -> Option<&mut Reader> {
        let window = self.window.as_mut().filter(|open| open.id == id);
        let window = window.map(|open| &mut open.reader);
        let settings = self.settings.as_mut().filter(|settings| settings.id == id);
        window.or(settings.map(|settings| &mut settings.reader))
    }

    /// Something has the keyboard that the toolkit moves it in, and a screen reader wants to know.
    fn looks(&self) -> bool {
        let window = self.window.as_ref().is_some_and(|open| open.reader.listens());
        let settings = self.settings.as_ref().is_some_and(|open| open.reader.listens());
        settings || (window && (self.searching || self.dialogs.front().is_some()))
    }

    fn color(&mut self, update: ColorPickerUpdate) -> Task<Message> {
        dialogs::color(self.picker.as_mut(), update)
    }

    /// A click on a tab brings it to the front, and a double click renames it.
    fn select(&mut self, entity: Entity) {
        let Some(session) = self.bar.tab(entity) else {
            return;
        };
        self.bar.clicked(session, Instant::now());
        let mut terminals = self.terminals.borrow_mut();
        terminals.surface.runner.update(|app| app.raise(session));
    }

    fn rename(&mut self, session: SessionId) -> Task<Message> {
        let dialog = Dialog::rename(&mut self.terminals.borrow_mut().surface.runner, session);
        self.ask(dialog)
    }

    fn screen_changed(&mut self, output: WlOutput, screen: Option<Screen>) {
        let known = self.screens.iter().position(|(known, _)| *known == output);
        match (known, screen) {
            (Some(index), None) => {
                self.screens.remove(index);
            }
            (Some(index), Some(screen)) => {
                if let Some((_, before)) = self.screens.get_mut(index) {
                    *before = screen;
                }
            }
            (None, Some(screen)) => self.screens.push((output, screen)),
            (None, None) => {}
        }
        let screens = self.screens.iter().map(|(_, screen)| screen.clone()).collect();
        let terminals = self.terminals.borrow();
        terminals.surface.runner.front().screens.replace(screens);
        drop(terminals);
        self.tray();
    }

    /// Why the program of the terminal did not start, where it would be empty otherwise.
    fn failed(&self) -> Option<Element<'_, Message>> {
        let terminals = self.terminals.borrow();
        let active = terminals.surface.active()?;
        let reason = terminals.surface.failed()?.to_owned();
        let again = button::suggested(tr("@action:button", "Try Again")).on_press(Message::Retry(active));
        let card = widget::column::with_children(vec![
            widget::text::title4(tr("@info", "The shell could not start.")).into(),
            widget::text::body(reason).into(),
            again.into(),
        ])
        .spacing(theme::spacing().space_s)
        .align_x(Alignment::Center);
        let card = widget::container(card)
            .class(theme::Container::Dialog(false))
            .padding(theme::spacing().space_m)
            .max_width(480.0);
        Some(widget::container(card).center(Length::Fill).into())
    }
}

/// While the welcome waits for a shortcut, all keys are for it.
fn recorded(event: Event, _: event::Status, id: window::Id) -> Option<Message> {
    let (held, key) = settings::pressed(&event)?;
    Some(Message::Keys(id, shortcuts::sequence(held, key)?))
}

/// After a key or a click, the keyboard may be at another control.
fn released(event: Event, _: event::Status, _: window::Id) -> Option<Message> {
    let released = matches!(
        event,
        Event::Keyboard(keyboard::Event::KeyReleased { .. }) | Event::Mouse(mouse::Event::ButtonReleased(_))
    );
    released.then_some(Message::Look)
}

/// Only while a menu or the settings go: a message for each frame would lead to the next one.
fn drawn(event: Event, _: event::Status, id: window::Id) -> Option<Message> {
    matches!(event, Event::Window(window::Event::RedrawRequested(_))).then_some(Message::Frame(id))
}

fn close_menu(menu: window::Id) -> Task<Message> {
    cosmic::task::message(cosmic::Action::Surface(surface::Action::DestroyPopup(menu)))
}

/// The keys that the window wants to know beside what reaches its widgets.
fn heard(event: Event, status: event::Status, id: window::Id) -> Option<Message> {
    match event {
        Event::Keyboard(keyboard::Event::KeyPressed {
            key: keyboard::Key::Named(keyboard::key::Named::Escape),
            ..
        }) => Some(Message::Escape(id)),
        // Where no button or field has the keyboard.
        Event::Keyboard(keyboard::Event::KeyPressed {
            key: keyboard::Key::Named(keyboard::key::Named::Enter),
            ..
        }) if status == event::Status::Ignored => Some(Message::Return(id)),
        _ => None,
    }
}

/// What COSMIC tells. It has a listener of its own that stays: where one takes the place of
/// another, the toolkit drops what the old one did not pass on yet.
fn told(event: Event, _: event::Status, id: window::Id) -> Option<Message> {
    let Event::PlatformSpecific(PlatformSpecific::Wayland(event)) = event else {
        return None;
    };
    match event {
        wayland::Event::Output(event, output) => {
            let info = match event {
                OutputEvent::Created(info) => Some(info?),
                OutputEvent::InfoUpdate(info) => Some(info),
                OutputEvent::Removed => None,
            };
            let screen = info.map(|info| {
                let name = info.name.unwrap_or_else(|| info.id.to_string());
                (name, info.logical_size.unwrap_or_default())
            });
            Some(Message::Screen(output, screen))
        }
        wayland::Event::Layer(LayerEvent::Focused, ..) => Some(Message::Focus(id, true)),
        wayland::Event::Layer(LayerEvent::Unfocused, ..) => Some(Message::Focus(id, false)),
        wayland::Event::Layer(LayerEvent::Done, ..) => Some(Message::Closed(id)),
        wayland::Event::Popup(PopupEvent::Focused, _, id) => Some(Message::Popup(id, true)),
        wayland::Event::Popup(PopupEvent::Done, _, id) => Some(Message::Popup(id, false)),
        _ => None,
    }
}

impl Application for Kudari {
    type Executor = cosmic::executor::Default;
    type Flags = Flags;
    type Message = Message;
    const APP_ID: &'static str = "io.github.marcjose.kudari.cosmic";

    fn core(&self) -> &Core {
        &self.core
    }

    fn core_mut(&mut self) -> &mut Core {
        &mut self.core
    }

    fn init(mut core: Core, Flags(start): Flags) -> (Self, Task<Message>) {
        // Tab and Escape belong to the terminals.
        core.set_keyboard_nav(false);
        // The toolkit would blur all of the window with a frosted theme, whatever the settings say.
        core.set_auto_blur(Auto::Popup.into());
        listen(|event| post::send(Mail::Terminal(event)), &BOARD);
        let mut terminals = Terminals::new(Runner::new(Cosmic::default()));
        terminals.surface.runner.start();
        if start.opens() && !terminals.surface.runner.app().window_visible() {
            terminals.surface.runner.toggle_window();
        }
        LazyLock::force(&AGENTS);
        let mut kudari = Self {
            core,
            terminals: RefCell::new(terminals),
            screens: Vec::new(),
            window: None,
            dialogs: Dialogs::default(),
            picker: None,
            bar: Bar::default(),
            popup: Popup::default(),
            opened: None,
            menus: Menus::default(),
            settings: None,
            closing: None,
            files: 0,
            agents: false,
            dragged: None,
            search: None,
            searching: false,
            clock: None,
            since: Instant::now(),
        };
        let task = Task::batch([kudari.effects(), kudari.wind()]);
        (kudari, task)
    }

    fn subscription(&self) -> Subscription<Message> {
        let settings = self
            .settings
            .as_ref()
            .map(|settings| Subscription::batch([settings::told, settings.listener()].map(event::listen_with)));
        let records = matches!(self.dialogs.front(), Some(Dialog::Welcome(welcome)) if welcome.records);
        let listener = if records { recorded } else { heard };
        let always = [
            post::bell().map(|()| Message::Mail),
            event::listen_with(told),
            event::listen_with(listener),
        ];
        let looks = self.looks().then(|| event::listen_with(released));
        let waits = self.menus.going.is_some() || self.closing.is_some();
        let frames = waits.then(|| event::listen_raw(drawn));
        Subscription::batch(always.into_iter().chain(settings).chain(looks).chain(frames))
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        let mut tasks = Vec::new();
        let looks = matches!(message, Message::Look);
        match message {
            Message::Mail => {
                for mail in post::take() {
                    if let Mail::Reads(id, request) = &mail {
                        let wish = self.reader(*id).and_then(|reader| reader.answer(request));
                        tasks.extend(wish.map(|message| self.update(message)));
                    }
                    let asks = matches!(mail, Mail::Asks(..));
                    if matches!(mail, Mail::File(..) | Mail::Printed) {
                        self.files = self.files.saturating_sub(1);
                        tasks.push(self.step_forward());
                    }
                    let dialog = self.terminals.borrow_mut().read(mail);
                    if asks && dialog.is_none() {
                        // The agent went meanwhile, and nothing is left to wait for.
                        self.menus_changed();
                    }
                    tasks.extend(dialog.map(|dialog| self.ask(dialog)));
                }
            }
            Message::Poll => self.terminals.borrow_mut().poll(),
            Message::Theme => self.terminals.borrow_mut().surface.runner.theme_changed(),
            Message::Screen(output, screen) => {
                self.screen_changed(output, screen);
                tasks.push(self.place());
            }
            Message::Focus(id, focused) => {
                if self.is_window(id) {
                    self.terminals.borrow_mut().focus(focused);
                    if focused {
                        DESKTOP.seen();
                        tasks.push(self.focused(id));
                    }
                }
            }
            Message::Settled(id, turn) => {
                if self.is_window(id) {
                    tasks.push(self.settings_go());
                }
                if self.is_window(id) && !self.menus.are_open() && self.menus.turn == turn {
                    tasks.push(self.menu_goes());
                    tasks.push(self.focused(id));
                }
            }
            Message::Frame(id) => {
                if self.is_window(id)
                    && let Some((_, frames)) = &mut self.closing
                {
                    *frames += 1;
                    if *frames >= ASKED {
                        tasks.push(self.settings_go());
                    }
                }
                if self.is_window(id)
                    && let Some((_, frames)) = &mut self.menus.going
                {
                    *frames += 1;
                    if *frames >= ASKED {
                        tasks.push(self.menu_goes());
                    }
                }
            }
            Message::Closed(id) => {
                // Its screen may be gone; the window then opens on another one.
                if self.window.take_if(|open| open.id == id).is_some() {
                    self.gone();
                    tasks.push(self.settings_go());
                }
            }
            Message::Answer(accepted) => tasks.push(self.answer(accepted)),
            Message::Escape(id) | Message::Return(id) if !self.is_window(id) => {}
            Message::Escape(_) if self.dialogs.front().is_some() => tasks.push(self.answer(false)),
            // A dialog with a field hears it from there.
            Message::Return(_) => {
                let dialog = self.dialogs.front();
                let dialog = dialog.filter(|dialog| !matches!(dialog, Dialog::Rename(..) | Dialog::History(..)));
                if let Some(accepts) = dialog.map(Dialog::takes_return) {
                    tasks.push(self.answer(accepts));
                }
            }
            Message::Escape(_) if self.searching && !self.menus.are_open() => self.close_search(),
            Message::Typed(text) => {
                if let Some(dialog) = self.dialogs.front_mut() {
                    dialog.typed(&text);
                }
            }
            Message::Color(update) => tasks.push(self.color(update)),
            Message::Keys(id, keys) => {
                let here = self.is_window(id);
                if let Some(Dialog::Welcome(welcome)) = self.dialogs.front_mut().filter(|_| here) {
                    welcome.recorded(keys);
                }
            }
            Message::Record => {
                if let Some(Dialog::Welcome(welcome)) = self.dialogs.front_mut() {
                    welcome.records = !welcome.records;
                }
            }
            Message::Autostart(on) => {
                if let Some(Dialog::Welcome(welcome)) = self.dialogs.front_mut() {
                    welcome.autostart = Some(on);
                }
            }
            Message::Import(on) => {
                if let Some(Dialog::Welcome(welcome)) = self.dialogs.front_mut() {
                    welcome.import = Some(on);
                }
            }
            Message::Settings(message) => tasks.push(self.change_settings(message)),
            Message::Surface(surface::Action::DestroyPopup(menu)) => {
                let closes = self.menu_closes(menu);
                self.menus_changed();
                tasks.push(closes);
            }
            Message::Surface(action) => {
                if matches!(action, surface::Action::Popup(..)) {
                    // The next one may have the same id.
                    tasks.push(self.menu_goes());
                    self.menus.coming = true;
                }
                self.menus_changed();
                tasks.push(cosmic::task::message(cosmic::Action::Surface(action)));
            }
            Message::Popup(id, true) => {
                self.menus.coming = false;
                if self.menus.gone != Some(id) && !self.menus.shown.contains(&id) {
                    self.menus.shown.push(id);
                }
                if let Some(pick) = self.menus.picked.take() {
                    tasks.push(self.update(Message::Picks(pick)));
                }
            }
            // COSMIC closed the menu for something else, which has the keyboard now.
            Message::Popup(id, false) => {
                self.menus.coming = false;
                self.menus.picked = None;
                if self.menus.shown.contains(&id) {
                    self.menus.shown.retain(|known| *known != id);
                    self.menus_changed();
                    let mut terminals = self.terminals.borrow_mut();
                    let runner = &mut terminals.surface.runner;
                    if self.menus.shown.is_empty() && !runner.front().focus.get() {
                        runner.focus_is_back();
                        runner.focus_lost();
                    }
                }
            }
            Message::OpenMenu(which, corner) => {
                self.opened = Some(which);
                self.open_menu(Place::At(corner), |surface| match which {
                    Which::Window => surface.runner.main_menu(),
                    Which::Sessions => surface.runner.session_menu(),
                });
            }
            Message::Sessions => self.open_menu(Place::Pointer, |surface| surface.runner.session_menu()),
            Message::TerminalMenu(place) => self.open_menu(Place::At(place), |surface| {
                surface.menu((place.x.into(), place.y.into()), &menus::SIGNALS)
            }),
            Message::DropMenu(place, menu) => self.open_menu(Place::At(place), |_| menu),
            Message::TabMenu(entity) => {
                if let Some(session) = self.bar.tab(entity) {
                    self.open_tab_menu(Place::Pointer, session);
                }
            }
            Message::Pick(pick) => tasks.push(self.pick(pick)),
            Message::Action(name) => self.terminals.borrow_mut().surface.runner.trigger(name, true),
            Message::KeepOpen(keep) => self.terminals.borrow_mut().surface.runner.trigger("keep-open", keep),
            Message::Select(entity) => self.select(entity),
            Message::Clicked => {
                if let Some(session) = self.bar.released() {
                    tasks.push(self.rename(session));
                }
            }
            Message::Close(entity) => {
                if let Some(session) = self.bar.tab(entity) {
                    let mut terminals = self.terminals.borrow_mut();
                    terminals.surface.runner.trigger_for(session, "close-session", false);
                }
            }
            Message::Move(event) => {
                if let Some((session, target)) = self.bar.moved(event) {
                    let mut terminals = self.terminals.borrow_mut();
                    terminals.surface.runner.update(|app| app.drop_tab(session, target));
                }
            }
            Message::Scroll(delta) => {
                let tabs = self.bar.scrolled(delta);
                let mut terminals = self.terminals.borrow_mut();
                for _ in 0..tabs.abs() {
                    terminals.surface.runner.update(if tabs > 0 {
                        App::select_next_tab
                    } else {
                        App::select_previous_tab
                    });
                }
            }
            Message::Revoke => self.terminals.borrow_mut().surface.runner.update(App::revoke_agents),
            Message::Grip(bottom) => tasks.push(self.drag(bottom)),
            Message::GripLeft => self.let_go(),
            Message::Retry(terminal) => {
                let mut terminals = self.terminals.borrow_mut();
                terminals.surface.runner.update(|app| app.retry_start(terminal));
            }
            Message::Searching(has_keys) => self.searching = has_keys && self.search.is_some(),
            Message::SearchText(text) => self.with_search(|search, surface| search.typed(surface, text)),
            Message::Submit => {
                let back = self.terminals.borrow().shifted();
                let way = if back { Way::Backwards } else { Way::Forwards };
                self.with_search(|search, surface| search.find(surface, way));
            }
            Message::Find(way) => self.with_search(|search, surface| search.find(surface, way)),
            Message::Switch(switch) => self.with_search(|search, surface| search.switch(surface, switch)),
            Message::CloseSearch => self.close_search(),
            Message::Raise(entity) => {
                if let Some(session) = self.bar.tab(entity) {
                    self.terminals
                        .borrow_mut()
                        .surface
                        .runner
                        .update(|app| app.raise(session));
                }
            }
            Message::OpenMenuAt(which) => {
                self.opened = Some(which);
                let right = which == Which::Window;
                self.open_menu(Place::Bar { right }, |surface| match which {
                    Which::Window => surface.runner.main_menu(),
                    Which::Sessions => surface.runner.session_menu(),
                });
            }
            Message::Picks(pick) if self.menus.coming => self.menus.picked = Some(pick),
            Message::Picks(pick) => {
                // As the toolkit does it for a click.
                if let Some(menu) = self.menus.shown.first().copied() {
                    let closes = surface::action::destroy_popup(menu);
                    tasks.push(self.update(Message::Surface(closes)));
                }
                tasks.push(self.pick(pick));
            }
            Message::Places(id, places) => {
                if let Some(reader) = self.reader(id) {
                    reader.found(places);
                }
            }
            Message::Effects | Message::Read | Message::Look | Message::Escape(_) => {}
        }
        tasks.push(self.effects());
        tasks.push(self.shape());
        tasks.push(self.wind());
        tasks.push(self.tell(looks));
        Task::batch(tasks)
    }

    /// Kudari was started again, which opens or closes the window.
    fn dbus_activation(&mut self, message: dbus_activation::Message) -> Task<Message> {
        let start = Start::new(match message.msg {
            dbus_activation::Details::ActivateAction { action, .. } => Some(action),
            _ => None,
        });
        if !start.toggles(self.since.elapsed()) {
            return Task::none();
        }
        self.terminals.borrow_mut().surface.runner.toggle_window();
        Task::batch([self.effects(), self.shape(), self.wind(), self.tell(false)])
    }

    fn view(&self) -> Element<'_, Message> {
        widget::space::horizontal().into()
    }

    fn on_window_resize(&mut self, id: window::Id, _: f32, height: f32) {
        if let Some(reader) = self.reader(id) {
            reader.resized();
        }
        if let Some(settings) = self.settings.as_mut().filter(|settings| settings.id == id) {
            settings.height = height;
        }
    }

    fn view_window(&self, id: window::Id) -> Element<'_, Message> {
        let closing = self.closing.as_ref().map(|(settings, _)| settings);
        if let Some(settings) = self.settings.iter().chain(closing).find(|settings| settings.id == id) {
            let terminals = self.terminals.borrow();
            return settings.view(terminals.surface.runner.front()).map(Message::Settings);
        }
        let asked = self.window.as_ref().and_then(|open| open.placement.size.1);
        let height = asked.map(|height| height as f32);
        let view = View {
            window: id,
            terminals: &self.terminals,
            // COSMIC gives them to the window though a menu has another one open.
            takes_keys: self.dialogs.front().is_none() && !self.searching && !self.menus.are_open(),
            height,
        };
        let mut parts: Vec<Element<'_, Message>> = vec![match self.failed() {
            Some(card) => iced::widget::stack![Element::from(view), card].into(),
            None => view.into(),
        }];
        parts.extend(self.search.as_ref().map(finder::view));
        parts.push(
            self.bar
                .view(&self.terminals.borrow().surface.runner, self.opened, self.agents),
        );
        let mut layers = vec![
            widget::column::with_children(parts).into(),
            Opener::new(&self.popup, id).into(),
        ];
        if !self.terminals.borrow().surface.runner.app().fullscreen() {
            layers.push(widget::container(Grip).align_bottom(Length::Fill).into());
        }
        let window = iced::widget::stack(layers);
        let mut shown = widget::popover(window).modal(true);
        if let Some(dialog) = self.dialogs.front() {
            shown = shown.popup(dialogs::view(dialog, self.picker.as_ref(), self.height()));
        }
        Frame {
            inside: shown.into(),
            height,
            shortcuts: (self.searching && self.dialogs.front().is_none() && !self.menus.are_open())
                .then_some(&self.terminals),
        }
        .into()
    }

    /// The terminals draw their background themselves, which may let the desktop through.
    fn style(&self) -> Option<iced::theme::Style> {
        let theme = theme::active();
        let ink = theme.cosmic().on_bg_color().into();
        Some(iced::theme::Style {
            background_color: iced::Color::TRANSPARENT,
            text_color: ink,
            icon_color: ink,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_blur_is_where_something_shines_through() {
        let top = |blur: Blur| {
            blur.area()
                .map(|area| area.iter().map(|part| part.y).collect::<Vec<_>>())
        };
        assert_eq!(top(Blur::new(false, false, 300)), None);
        assert_eq!(top(Blur::new(true, false, 300)), Some(vec![0.0]));
        assert_eq!(top(Blur::new(true, true, 300)), Some(vec![0.0]));
        assert_eq!(top(Blur::new(false, true, 300)), Some(vec![300.0]), "not the terminals");
    }
    use kudari_core::settings::Store;

    struct Table(Vec<(&'static str, &'static str)>);

    impl Store for Table {
        fn read(&self, _: &str, key: &str, default: &str) -> String {
            let found = self.0.iter().find(|(name, _)| *name == key);
            found.map_or(default, |(_, value)| value).to_owned()
        }

        fn write(&self, _: &str, _: &str, _: &str) {}
    }

    fn place(values: &[(&'static str, &'static str)], fullscreen: bool) -> Placement {
        let settings = Settings::load(&Table(values.to_vec()));
        Placement::new(&settings, settings.height, fullscreen, (2000, 1000))
    }

    #[test]
    fn the_window_stands_at_the_top_as_the_settings_say() {
        let usual = place(&[("Width", "80"), ("Height", "40"), ("Position", "50")], false);
        assert_eq!(usual.anchor, Anchor::TOP | Anchor::LEFT);
        assert_eq!((usual.left, usual.size), (200, (Some(1600), Some(400))));
        assert_eq!(usual.zone(), 0, "below the panel");
        let right = place(&[("Width", "80"), ("Position", "100")], false);
        assert_eq!(right.left, 400);
    }

    #[test]
    fn a_window_as_large_as_the_screen_leaves_room_for_the_panels() {
        let wide = place(&[("Width", "100"), ("Height", "40"), ("Position", "70")], false);
        assert_eq!(wide.anchor, Anchor::TOP | Anchor::LEFT | Anchor::RIGHT);
        assert_eq!((wide.left, wide.size), (0, (None, Some(400))));
        let all = Anchor::TOP | Anchor::LEFT | Anchor::RIGHT | Anchor::BOTTOM;
        assert_eq!(place(&[("Width", "100"), ("Height", "100")], false).anchor, all);
        // A window over the whole screen covers them.
        let full = place(&[("Width", "80"), ("Height", "40")], true);
        assert_eq!(
            (full.anchor, full.size, full.left, full.zone()),
            (all, (None, None), 0, -1)
        );
    }
}
