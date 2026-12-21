// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! The window with the terminals, and what the app wants of it.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::sync::LazyLock;
use std::time::{Duration, Instant};

use adw::prelude::*;
use gtk::{gio, glib};
use kudari_core::app::{App, Effect, TerminalCommand};
use kudari_core::dialogs::{Dialog, Dialogs, Welcome, action_title};
use kudari_core::driver;
use kudari_core::i18n::tr;
use kudari_core::runner::{Runner, listen};
use kudari_core::services::GlobalShortcut;
use kudari_core::sessions::{SessionId, TerminalId};
use kudari_core::settings::Settings as Values;
use kudari_core::surface::{Surface, Way};
use kudari_core::tabs::Inks;
use kudari_core::welcome::Hint;
use kudari_core::{services, terminal};
use kudari_freedesktop::Event as Desktop;
use serde_json::Value;

use crate::bar::Bar;
use crate::dialogs::{self, Shown};
use crate::finder::{Search, Wish};
use crate::grip::{self, Hold};
use crate::later::Later;
use crate::look::Look;
use crate::menu::Menus;
use crate::post::{self, Mail};
use crate::print;
use crate::services::{AGENTS, BOARD, DESKTOP, Gnome, copy, flush_settings, screens};
use crate::settings::Settings;
use crate::shell::{self, Shell};
use crate::terminals::{Terminals, View};

/// How long the keyboard is gone until the window counts as left. As a menu opens, it goes from the
/// window to the menu, and for GTK the window has none in between.
const LEAVES: Duration = Duration::from_millis(50);

pub struct Kudari {
    app: adw::Application,
    window: adw::ApplicationWindow,
    /// Its name for the extension.
    path: String,
    view: View,
    terminals: Terminals,
    /// What shows instead of a terminal whose program did not start.
    failed: adw::StatusPage,
    search: Search,
    bar: Rc<Bar>,
    /// The lower edge, and the height in percent that the user drags it to.
    grip: gtk::Box,
    dragged: Cell<Option<i32>>,
    menus: Menus,
    /// The menu of the terminals that opens once the window has the keyboard, and where.
    waits: RefCell<Option<(Value, (f64, f64))>>,
    /// The window with the settings, while it is open.
    settings: RefCell<Option<Rc<Settings>>>,
    dialogs: RefCell<Dialogs>,
    /// The first of them, as it shows.
    asks: RefCell<Option<(Dialog, Shown)>>,
    /// How many dialogs for files and printing are open, which are windows of GNOME.
    others: Cell<u32>,
    /// The window lost the keyboard a moment ago.
    leaves: RefCell<Option<Later>>,
    /// The colors or fonts of GNOME changed, and Kudari takes them in a moment.
    restyles: Cell<bool>,
    /// The next look at titles and monitors, and how often it comes.
    look: RefCell<Option<(Duration, Later)>>,
    /// When the terminals change by themselves, as for a cursor that blinks.
    tick: RefCell<Option<(Instant, Later)>>,
}

impl Kudari {
    pub fn new(app: &adw::Application) -> Rc<Self> {
        let mails = post::open();
        listen(|event| post::send(Mail::Terminal(event)), &BOARD);
        let view = View::new();
        let folder = app.dbus_object_path().unwrap_or_default();
        let shell = Shell::new(app.dbus_connection());
        let runner = Runner::new(Gnome::new(Look::new(view.create_pango_context()), shell));
        let kudari = Rc::new_cyclic(|weak: &Weak<Self>| {
            let failed = Self::failed_page(weak);
            let over = gtk::Overlay::builder().child(&view).build();
            over.add_overlay(&failed);
            let wishes = weak.clone();
            let search = Search::new(move |wish| {
                if let Some(kudari) = wishes.upgrade() {
                    kudari.search(wish);
                }
            });
            let picks = weak.clone();
            let menus = Menus::new(move |entry, tab| {
                if let Some(kudari) = picks.upgrade() {
                    kudari.pick(entry, tab);
                }
            });
            let bar = Bar::new(weak, &menus);
            // Not the view with bars of the toolkit, which moves the window with them.
            let bars = gtk::Box::builder()
                .orientation(gtk::Orientation::Vertical)
                .css_classes(["kudari-bars"])
                .build();
            bars.append(&search.widget);
            bars.append(&bar.widget);
            let content = gtk::Box::new(gtk::Orientation::Vertical, 0);
            content.append(&over);
            content.append(&bars);
            content.append(&runner.front().look.widget);
            let holds = weak.clone();
            let grip = grip::new(move |hold| {
                if let Some(kudari) = holds.upgrade() {
                    kudari.drag(hold);
                }
            });
            let whole = gtk::Overlay::builder().child(&content).build();
            whole.add_overlay(&grip);
            whole.add_controller(Self::shortcuts(weak));
            let window = adw::ApplicationWindow::builder()
                .application(app)
                .title("Kudari")
                .decorated(false)
                .content(&whole)
                .build();
            window.add_css_class("kudari");
            Self {
                app: app.clone(),
                path: format!("{folder}/window/{}", window.id()),
                window,
                view,
                terminals: Rc::new(RefCell::new(Surface::new(runner))),
                failed,
                search,
                bar,
                grip,
                dragged: Cell::default(),
                menus,
                waits: RefCell::default(),
                settings: RefCell::default(),
                dialogs: RefCell::default(),
                asks: RefCell::default(),
                others: Cell::default(),
                leaves: RefCell::default(),
                restyles: Cell::default(),
                look: RefCell::default(),
                tick: RefCell::default(),
            }
        });
        kudari.connect(mails);
        LazyLock::force(&AGENTS);
        kudari.terminals.borrow_mut().runner.start();
        kudari.react();
        kudari
    }

    /// Tells why a program did not start, with a button for another try.
    fn failed_page(kudari: &Weak<Self>) -> adw::StatusPage {
        let again = gtk::Button::builder()
            .label(tr("@action:button", "Try Again"))
            .halign(gtk::Align::Center)
            .css_classes(["pill", "suggested-action"])
            .build();
        let kudari = kudari.clone();
        again.connect_clicked(move |_| {
            if let Some(kudari) = kudari.upgrade() {
                let active = kudari.terminals.borrow().active();
                if let Some(terminal) = active {
                    kudari.run(|runner| runner.update(|app| app.retry_start(terminal)));
                }
                kudari.view.grab_focus();
            }
        });
        adw::StatusPage::builder()
            .title(tr("@info", "The shell could not start."))
            .child(&again)
            .css_classes(["compact", "background"])
            .visible(false)
            .build()
    }

    /// The shortcuts while something beside the terminals has the keyboard, as the field of the search.
    /// The terminals see to those that they get themselves.
    fn shortcuts(kudari: &Weak<Self>) -> gtk::EventControllerKey {
        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let kudari = kudari.clone();
        keys.connect_key_pressed(move |_, key, code, held| {
            let Some(kudari) = kudari.upgrade() else {
                return glib::Propagation::Proceed;
            };
            let focus = gtk::prelude::GtkWindowExt::focus(&kudari.window);
            let beside = focus.is_some_and(|focus| {
                // A menu has a window of its own.
                let here = focus.native().is_some_and(|native| native == kudari.window);
                here && focus != kudari.view && !focus.is_ancestor(&kudari.view)
            });
            if beside && !kudari.has_dialog() && kudari.view.shortcut(key, code, held) {
                glib::Propagation::Stop
            } else {
                glib::Propagation::Proceed
            }
        });
        keys
    }

    /// The user drags the lower edge, or let go of it. The settings get the height once, at the end;
    /// until then, the programs keep their size.
    fn drag(self: &Rc<Self>, hold: Hold) {
        match hold {
            Hold::At(bottom) => {
                let most = {
                    let mut terminals = self.terminals.borrow_mut();
                    terminals.drag_edge(true);
                    let runner = &terminals.runner;
                    services::work_area(runner.front(), runner.settings().screen).height
                };
                let height = Some(Values::height_to(bottom, most));
                if self.dragged.replace(height) != height {
                    self.place();
                }
            }
            Hold::Gone => {
                let height = self.dragged.take();
                self.with(|surface| {
                    if let Some(height) = height {
                        surface.runner.set_height(height);
                    }
                    surface.drag_edge(false);
                });
            }
        }
    }

    fn connect(self: &Rc<Self>, mut mails: futures_channel::mpsc::UnboundedReceiver<Mail>) {
        let weak = Rc::downgrade(self);
        let menus = weak.clone();
        self.view.connect(
            self.terminals.clone(),
            move || {
                if let Some(kudari) = weak.upgrade() {
                    kudari.react();
                }
            },
            move |menu, place, clicked| {
                let Some(kudari) = menus.upgrade() else {
                    return;
                };
                if clicked {
                    kudari.menus.open(menu, None, &kudari.view, place);
                } else if kudari.window.is_active() {
                    kudari.menus.open_unasked(menu, &kudari.view, place);
                } else {
                    // Files came from another program, which has the keyboard.
                    kudari.waits.replace(Some((menu.clone(), place)));
                    kudari.refocus();
                }
            },
        );
        let weak = Rc::downgrade(self);
        self.window.connect_is_active_notify(move |window| {
            let Some(kudari) = weak.upgrade() else {
                return;
            };
            if window.is_active() {
                kudari.leaves.take();
                kudari.foreground(true);
                if let Some((menu, place)) = kudari.waits.take() {
                    kudari.menus.open_unasked(&menu, &kudari.view, place);
                }
                return;
            }
            let weak = weak.clone();
            kudari.leaves.replace(Some(Later::new(LEAVES, move || {
                if let Some(kudari) = weak.upgrade() {
                    if let Some(mut later) = kudari.leaves.take() {
                        later.came();
                    }
                    kudari.foreground(false);
                }
            })));
        });
        let grip = self.grip.clone();
        self.window
            .connect_fullscreened_notify(move |window| grip.set_visible(!window.is_fullscreen()));
        // As with the keys for it: the window goes, and Kudari stays.
        let weak = Rc::downgrade(self);
        self.window.connect_close_request(move |window| {
            if let Some(kudari) = weak.upgrade().filter(|_| window.is_visible()) {
                kudari.toggle();
            }
            glib::Propagation::Stop
        });
        let weak = Rc::downgrade(self);
        let restyle = move || {
            if let Some(kudari) = weak.upgrade() {
                kudari.restyle();
            }
        };
        self.terminals.borrow().runner.front().look.connect(restyle.clone());
        self.view.connect_texts(restyle);
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            while let Ok(mail) = mails.recv().await {
                let Some(kudari) = weak.upgrade() else {
                    return;
                };
                kudari.read(mail);
                // Those that came together have one frame together.
                while let Ok(mail) = mails.try_recv() {
                    kudari.read(mail);
                }
                kudari.react();
            }
        });
    }

    /// Asks for the keyboard for the open window.
    fn refocus(&self) {
        let focused = self.terminals.borrow().runner.front().shell.focus(&self.path);
        if !focused {
            self.window.present();
        }
    }

    /// Opens or closes the window.
    pub fn toggle(self: &Rc<Self>) {
        self.terminals.borrow_mut().runner.toggle_window();
        self.react();
    }

    /// Opens the window, if it is not open.
    pub fn open(self: &Rc<Self>) {
        let open = self.terminals.borrow().runner.app().window_visible();
        if !open {
            self.toggle();
        }
    }

    /// Lets the app do something, and then does what follows from it.
    pub fn run<R>(self: &Rc<Self>, action: impl FnOnce(&mut Runner<Gnome>) -> R) -> R {
        self.with(|surface| action(&mut surface.runner))
    }

    /// The same with the terminals as they show.
    pub fn with<R>(self: &Rc<Self>, action: impl FnOnce(&mut Surface<Gnome>) -> R) -> R {
        let result = action(&mut self.terminals.borrow_mut());
        self.react();
        result
    }

    /// Asks the app for something, which changes nothing.
    pub fn look_at<R>(&self, asks: impl FnOnce(&Runner<Gnome>) -> R) -> R {
        asks(&self.terminals.borrow().runner)
    }

    pub fn app(&self) -> &adw::Application {
        &self.app
    }

    /// Opens the settings on a page, or shows those that are open already.
    fn open_settings(self: &Rc<Self>, page: Option<&str>) {
        let open = self.settings.borrow().clone();
        if let Some(settings) = open {
            settings.present(page);
            return;
        }
        let settings = Settings::open(self, page);
        self.settings.replace(Some(settings));
        self.settings_changed();
    }

    pub fn settings_closed(&self) {
        self.settings.take();
        self.settings_changed();
    }

    /// The settings opened or closed, and this window goes below them or back above the others.
    fn settings_changed(&self) {
        if self.window.is_visible() {
            self.place();
        }
    }

    pub fn trigger(self: &Rc<Self>, name: &str, checked: bool) {
        self.run(|runner| runner.trigger(name, checked));
    }

    /// Does what the user picked in a menu, in that of a tab for that.
    pub fn pick(self: &Rc<Self>, entry: &Value, tab: Option<SessionId>) {
        if let Some(dialog) = self.run(|runner| runner.pick(entry, tab)) {
            self.ask(dialog);
        }
    }

    pub fn main_menu(&self) -> Value {
        self.terminals.borrow().runner.main_menu()
    }

    pub fn tab_menu(&self, session: SessionId) -> Value {
        self.terminals.borrow_mut().runner.tab_menu(session)
    }

    /// Asks for the name of a tab.
    pub fn rename(self: &Rc<Self>, session: SessionId) {
        let dialog = Dialog::rename(&mut self.terminals.borrow_mut().runner, session);
        self.ask(dialog);
    }

    /// Opens the search, or finds the next one if it is open.
    fn find(self: &Rc<Self>, terminal: TerminalId, way: Option<Way>) {
        match way.filter(|_| self.search.terminal().is_some()) {
            Some(way) => self.search(Wish::Find(way)),
            None => self.search.open(terminal),
        }
    }

    fn search(self: &Rc<Self>, wish: Wish) {
        if matches!(wish, Wish::Close) {
            self.search.close(&mut self.terminals.borrow_mut());
            self.view.grab_focus();
        } else {
            self.search.wish(wish, &mut self.terminals.borrow_mut());
            self.search.update();
        }
        self.react();
    }

    /// Takes the colors and fonts of GNOME anew, once for all that changed together. The toolkit has
    /// them only after it told of them, but before the next frame.
    fn restyle(self: &Rc<Self>) {
        if self.restyles.replace(true) {
            return;
        }
        let weak = Rc::downgrade(self);
        glib::idle_add_local_full(glib::Priority::HIGH_IDLE, move || {
            if let Some(kudari) = weak.upgrade() {
                kudari.restyles.set(false);
                let texts = kudari.view.create_pango_context();
                kudari.run(|runner| {
                    let look = &runner.front().look;
                    look.set_texts(texts);
                    look.read_font();
                    runner.theme_changed();
                });
            }
            glib::ControlFlow::Break
        });
    }

    fn read(self: &Rc<Self>, mail: Mail) {
        let mut terminals = self.terminals.borrow_mut();
        match mail {
            Mail::Terminal(event) => terminals.runner.event(event),
            Mail::HintFiles(terminal, files) => terminals.hint_files(terminal, files),
            Mail::Copy(target, text, html) => copy(target, &text, html.as_deref()),
            Mail::Paste(terminal, text) => terminals.runner.paste_text(terminal, text),
            // Before the window opens, Kudari asks anyway.
            Mail::Shell => {
                DESKTOP.set_shortcut(&terminals.runner.front().toggle());
                drop(terminals);
                if self.window.is_visible() {
                    self.place();
                }
            }
            Mail::Agent(agent, request, promise) => {
                let runner = &mut terminals.runner;
                promise.keep(|| runner.agent_request(agent.as_deref(), request));
            }
            Mail::Script(call) => call(&mut terminals.runner),
            Mail::Desktop(Desktop::TrayActivated) => terminals.runner.tray_activated(),
            Mail::Desktop(Desktop::Picked(entry)) => {
                drop(terminals);
                self.pick(&entry, None);
            }
            Mail::Left(agent) => terminals.runner.update(|app| app.agent_gone(&agent)),
            Mail::Asks(agent, caller) => {
                let dialog = Dialog::agent(&terminals.runner, &agent, caller.asker());
                drop(terminals);
                match dialog {
                    Some(dialog) => self.ask(dialog),
                    // The agent went meanwhile, and nothing is left to wait for.
                    None => self.dialogs_changed(),
                }
            }
        }
    }

    /// The window got the keyboard or lost it.
    fn foreground(self: &Rc<Self>, active: bool) {
        let has_dialog = self.has_dialog();
        {
            let mut terminals = self.terminals.borrow_mut();
            terminals.runner.front().focus.set(active);
            if active && !has_dialog {
                terminals.runner.focus_is_back();
            }
            terminals.set_foreground(active);
            if active {
                DESKTOP.seen();
            } else {
                terminals.runner.focus_lost();
            }
        }
        self.react();
    }

    /// Does what the app left to the window, and shows what changed.
    fn react(self: &Rc<Self>) {
        let mut arranged = false;
        loop {
            let effects = {
                let mut terminals = self.terminals.borrow_mut();
                let effects = terminals.runner.front().effects.take();
                if effects.is_empty() {
                    break;
                }
                let left = effects.into_iter().filter_map(|effect| terminals.show(effect));
                left.collect::<Vec<_>>()
            };
            for effect in effects {
                arranged |= matches!(
                    effect,
                    Effect::Publish | Effect::PublishSettings | Effect::UpdateActions | Effect::Focus(_)
                );
                self.effect(effect);
            }
        }
        if arranged {
            self.arranged();
        }
        self.view.refresh();
        self.wind();
    }

    /// The icon in the tray has the menu of the window, with its states. A tray can come later.
    fn tray(&self) {
        let runner = &self.terminals.borrow().runner;
        if runner.settings().show_systray_icon {
            DESKTOP.set_menu(runner.main_menu());
        }
    }

    /// The tabs, their states or the terminal in front changed.
    pub fn arranged(self: &Rc<Self>) {
        self.tray();
        let (tabs, settings, palette, sessions, active, failed) = {
            let mut terminals = self.terminals.borrow_mut();
            let failed = terminals.failed().map(str::to_owned);
            let active = terminals.active();
            let runner = &mut terminals.runner;
            let tabs = runner.model().tabs;
            let settings = runner.settings().clone();
            let palette = runner.front().look.palette();
            (tabs, settings, palette, runner.session_menu(), active, failed)
        };
        let inks = Inks {
            text: &palette.header_foreground,
            accent: &palette.highlight,
        };
        self.bar.update(tabs, &settings, inks);
        self.bar.set_sessions(sessions);
        self.failed
            .set_description(failed.as_deref().map(glib::markup_escape_text).as_deref());
        let told = self.failed.is_visible();
        self.failed.set_visible(failed.is_some());
        if let Some(reason) = failed.filter(|_| !told) {
            let text = format!("{}\n{reason}", self.failed.title());
            self.view.announce(&text, gtk::AccessibleAnnouncementPriority::High);
        }
        if self.search.terminal().is_some_and(|terminal| Some(terminal) != active) {
            self.search(Wish::Close);
        }
    }

    fn effect(self: &Rc<Self>, effect: Effect) {
        match effect {
            Effect::WindowVisible(true) => {
                // GTK forgets a change of this right before the window closed.
                let fullscreen = self.terminals.borrow().runner.app().fullscreen();
                self.window.set_fullscreened(fullscreen);
                self.place();
                self.window.present();
                self.terminals.borrow_mut().runner.after_show();
            }
            Effect::WindowVisible(false) => self.window.set_visible(false),
            Effect::OpenSettings(page) => self.open_settings(page),
            Effect::PublishSettings => {
                let settings = self.settings.borrow().clone();
                if let Some(settings) = settings {
                    settings.refresh();
                }
                // As it opens, it gets its place anyway.
                if self.window.is_visible() {
                    self.place();
                }
            }
            Effect::Fullscreen(fullscreen) => self.window.set_fullscreened(fullscreen),
            Effect::Refocus => self.refocus(),
            Effect::FirstRun => self.welcome(),
            Effect::Ask(question) => self.ask(Dialog::Question(question)),
            Effect::RenameTab(session) => self.rename(session),
            Effect::Terminal {
                terminal,
                command: TerminalCommand::AdjustHistory,
            } => self.ask(Dialog::history(terminal)),
            Effect::Terminal {
                terminal,
                command: TerminalCommand::SaveOutput,
            } => self.save(terminal, "file_save_as", false),
            Effect::Terminal {
                terminal,
                command: TerminalCommand::AutoSave(true),
            } => self.save(terminal, "auto-save", true),
            Effect::Terminal {
                terminal,
                command: TerminalCommand::Print,
            } => self.print(terminal),
            Effect::TerminalAction { terminal, action } => match action.as_str() {
                "edit_find" => self.find(terminal, None),
                "edit_find_next" => self.find(terminal, Some(Way::Forwards)),
                "edit_find_prev" => self.find(terminal, Some(Way::Backwards)),
                _ => {}
            },
            Effect::OpenMenu => self.bar.open_menu(),
            Effect::OpenTabMenu(session) => {
                let menu = self.tab_menu(session);
                self.bar.open_tab_menu(session, &menu);
            }
            Effect::AskAgent(agent) => AGENTS.find(agent, |agent, caller| post::send(Mail::Asks(agent, caller))),
            Effect::CloseAgentQuestion => {
                self.dialogs
                    .borrow_mut()
                    .withdraw_agent(&mut self.terminals.borrow_mut().runner);
                self.next_dialog();
            }
            Effect::AgentAccess(access) => self.bar.show_agents(access),
            // A dialog keeps the keyboard until its answer.
            Effect::Focus(_) if self.asks.borrow().is_none() && self.others.get() == 0 => {
                self.view.grab_focus();
            }
            Effect::Quit => {
                let settings = self.settings.borrow().clone();
                if let Some(settings) = settings {
                    settings.ends();
                }
                flush_settings();
                self.app.quit();
            }
            // The terminals did their part.
            _ => {}
        }
    }

    /// Gives the window the size that the settings name, and with the extension also its place: above
    /// the windows of others if the user wants that, but never above that with the settings.
    fn place(&self) {
        let (area, width, height, placed) = {
            let terminals = self.terminals.borrow();
            let front = terminals.runner.front();
            front.shell.look(screens().into_iter().map(|(name, _)| name).collect());
            let settings = terminals.runner.settings();
            let area = services::work_area(front, settings.screen);
            let (left, width, height) =
                settings.place(self.dragged.get().unwrap_or(settings.height), (area.width, area.height));
            let placed = front.shell.area(&area.output).is_some_and(|(x, y, ..)| {
                let place = (x + left, y, width, height);
                let above = settings.keep_above && self.settings.borrow().is_none();
                front.shell.place(&self.path, place, above)
            });
            (area, width, height, placed)
        };
        if area.width > 0 && area.height > 0 {
            self.window.set_default_size(width, height);
        }
        if placed {
            self.window.add_css_class("placed");
        } else {
            self.window.remove_css_class("placed");
        }
    }

    /// Welcomes at the first start. Where GNOME lacks what a drop-down terminal needs, that offers the
    /// extension that brings it, or tells how to get it.
    fn welcome(self: &Rc<Self>) {
        let welcome = {
            let terminals = self.terminals.borrow();
            let front = terminals.runner.front();
            let mut welcome = Welcome::new(front);
            match shell::is_on().filter(|_| !welcome.hints.is_empty()) {
                Some(false) => {
                    let text = tr(
                        "@info",
                        "GNOME does not let a program place its window or take a global shortcut. Kudari's extension does both: the window slides down from the top of the screen, and F12 opens it and closes it again.",
                    );
                    welcome.hints = vec![Hint { text, line: None }];
                    welcome.extension = Some(true);
                }
                // One that GNOME knows comes in a moment.
                Some(true) if front.shell.is_known() => welcome.hints.clear(),
                Some(true) => welcome.hints = vec![needs_login()],
                None => {}
            }
            welcome
        };
        self.ask(Dialog::Welcome(welcome));
    }

    /// Asks for a file for the output of a terminal: for what is there, or for all from now `onwards`.
    fn save(self: &Rc<Self>, terminal: TerminalId, action: &str, onwards: bool) {
        let dialog = gtk::FileDialog::builder()
            .title(action_title(action))
            .initial_name("output.txt")
            .modal(true)
            .build();
        let folder = App::folder_of(terminal, &driver::Terminals { has_focus: false });
        dialog.set_initial_folder(folder.map(gio::File::for_path).as_ref());
        let closed = self.other_dialog();
        dialog.save(Some(&self.window), gio::Cancellable::NONE, move |file| {
            match file {
                // A place without a path, as on a server, is none for the thread of the terminal.
                Ok(file) => match file.path() {
                    Some(path) => driver::file_chosen(terminal, onwards, path),
                    None => eprintln!("kudari: no output can go to {}", file.uri()),
                },
                Err(error) if error.matches(gtk::DialogError::Dismissed) => {}
                Err(error) => eprintln!("kudari: GNOME has no dialog for files: {error}"),
            }
            closed();
        });
    }

    /// Asks for a printer for the output of a terminal.
    fn print(self: &Rc<Self>, terminal: TerminalId) {
        let Some(backend) = terminal::backend(terminal) else {
            return;
        };
        // As on the other desktops, in their font for text with a fixed width.
        let font = self.look_at(|runner| runner.front().look.fixed());
        let family = font.family().unwrap_or_else(|| "monospace".into());
        glib::spawn_future_local(print::ask(
            self.window.clone().upcast(),
            action_title("file_print"),
            backend.full_text(),
            family.into(),
            self.other_dialog(),
        ));
    }

    /// Keeps the window open for a dialog of GNOME, until the function that it gives runs.
    fn other_dialog(self: &Rc<Self>) -> impl FnOnce() + use<> {
        self.others.set(self.others.get() + 1);
        self.dialogs_changed();
        let weak = Rc::downgrade(self);
        move || {
            if let Some(kudari) = weak.upgrade() {
                kudari.others.set(kudari.others.get().saturating_sub(1));
                kudari.dialogs_changed();
                kudari.react();
            }
        }
    }

    /// Shows a dialog, after those that show already.
    fn ask(self: &Rc<Self>, dialog: Dialog) {
        self.dialogs
            .borrow_mut()
            .open(&mut self.terminals.borrow_mut().runner, dialog);
        // It is in the window, which the menu of the tray leaves closed.
        if !self.look_at(|runner| runner.app().window_visible()) {
            self.run(Runner::toggle_window);
        }
        self.next_dialog();
    }

    /// Shows the first dialog that waits, or none.
    fn next_dialog(self: &Rc<Self>) {
        let dialog = self.dialogs.borrow().front().cloned();
        let gone = self
            .asks
            .borrow_mut()
            .take_if(|(shown, _)| dialog.as_ref() != Some(shown));
        if let Some((_, gone)) = gone {
            gone.close();
        }
        if let Some(dialog) = dialog.filter(|_| self.asks.borrow().is_none()) {
            let weak = Rc::downgrade(self);
            let shown = dialogs::show(&dialog, &self.window, move |answer| {
                if let Some(kudari) = weak.upgrade() {
                    kudari.answer(answer);
                }
            });
            self.asks.replace(Some((dialog, shown)));
        }
        self.dialogs_changed();
    }

    /// The dialog that shows has its answer: what the user put in, or nothing.
    fn answer(self: &Rc<Self>, answer: Option<Dialog>) {
        // Kudari took it back itself.
        if self.asks.take().is_none() {
            return;
        }
        let accepted = answer.is_some();
        let extends = matches!(&answer, Some(Dialog::Welcome(welcome)) if welcome.extension == Some(true));
        {
            let mut dialogs = self.dialogs.borrow_mut();
            if let Some((front, answer)) = dialogs.front_mut().zip(answer) {
                *front = answer;
            }
            dialogs.answer(&mut self.terminals.borrow_mut().runner, accepted);
        }
        if extends {
            shell::turn_on();
            let known = self.look_at(|runner| runner.front().shell.is_known());
            if !known {
                let hints = vec![needs_login()];
                self.ask(Dialog::Welcome(Welcome {
                    hints,
                    ..Welcome::default()
                }));
            }
        }
        self.next_dialog();
        self.react();
    }

    fn has_dialog(&self) -> bool {
        self.dialogs.borrow().front().is_some() || self.others.get() > 0
    }

    /// The window stays open while a dialog shows.
    fn dialogs_changed(&self) {
        let open = self.has_dialog();
        let runner = &mut self.terminals.borrow_mut().runner;
        runner.set_dialog(open);
        // Most dialogs are in the window, so nothing of the focus moves as they close.
        if !open && runner.front().focus.get() {
            runner.focus_is_back();
        }
    }

    /// Sets the clocks for what comes by itself.
    fn wind(self: &Rc<Self>) {
        let (interval, due) = {
            let terminals = self.terminals.borrow();
            let due = terminals.next(Instant::now()).filter(|_| self.window.is_visible());
            (terminals.runner.poll_interval(), due)
        };
        let mut look = self.look.borrow_mut();
        if look.as_ref().is_none_or(|(before, _)| *before != interval) {
            let weak = Rc::downgrade(self);
            let later = Later::new(interval, move || {
                if let Some(kudari) = weak.upgrade() {
                    if let Some((_, mut later)) = kudari.look.take() {
                        later.came();
                    }
                    let releases = kudari.terminals.borrow_mut().poll(Instant::now());
                    kudari.react();
                    if releases && !kudari.window.is_visible() {
                        kudari.view.release();
                        // What GTK has on the graphics card goes with that, and comes again as the window opens.
                        gtk::prelude::WidgetExt::unrealize(&kudari.window);
                    }
                }
            });
            *look = Some((interval, later));
        }
        drop(look);
        let mut tick = self.tick.borrow_mut();
        if tick.as_ref().map(|(before, _)| *before) == due {
            return;
        }
        *tick = due.map(|due| {
            let weak = Rc::downgrade(self);
            let later = Later::new(due.saturating_duration_since(Instant::now()), move || {
                if let Some(kudari) = weak.upgrade() {
                    if let Some((_, mut later)) = kudari.tick.take() {
                        later.came();
                    }
                    // The next frame does what is due.
                    kudari.view.queue_draw();
                }
            });
            (due, later)
        });
    }
}

/// GNOME looks for extensions only at the login.
fn needs_login() -> Hint {
    let text = tr("@info", "GNOME finds Kudari's extension once you log out and in again.");
    Hint { text, line: None }
}
