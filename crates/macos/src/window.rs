// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! The window of Kudari: a panel at the top of a screen, which slides down and up again, shows the
//! view of the terminals and does what the app leaves to it. It takes the keyboard without making
//! Kudari the active program, as menus do: the program before stays active, and gets the keyboard
//! back as the window closes, also where it fills a screen of its own.

use std::cell::{Cell, OnceCell, RefCell};
use std::collections::VecDeque;
use std::rc::Rc;
use std::time::{Duration, Instant};

use block2::RcBlock;
use kudari_core::app::{App, Effect, TerminalCommand};
use kudari_core::dialogs::{Dialog, Dialogs, Welcome, action_title};
use kudari_core::driver;
use kudari_core::finder::Finder;
use kudari_core::menus;
use kudari_core::runner::{Runner, listen};
use kudari_core::services::{GlobalShortcut, Window, work_area};
use kudari_core::sessions::{SessionId, TerminalId};
use kudari_core::settings::Settings as Values;
use kudari_core::surface::{Surface, Way};
use kudari_core::terminal;
use objc2::rc::Retained;
use objc2::runtime::{NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{
    NSAccessibility, NSAccessibilityStandardWindowSubrole, NSAnimatablePropertyContainer, NSAnimationContext,
    NSApplication, NSAutoresizingMaskOptions, NSBackingStoreType, NSColor, NSEvent, NSEventType, NSFloatingWindowLevel,
    NSNormalWindowLevel, NSPanel, NSResponder, NSSavePanel, NSStatusWindowLevel, NSSystemColorsDidChangeNotification,
    NSView, NSVisualEffectBlendingMode, NSVisualEffectMaterial, NSVisualEffectState, NSVisualEffectView, NSWindow,
    NSWindowAnimationBehavior, NSWindowCollectionBehavior, NSWindowDelegate, NSWindowStyleMask,
};
use objc2_foundation::{
    MainThreadMarker, NSNotification, NSNotificationCenter, NSPoint, NSRect, NSRunLoop, NSSize, NSString,
};
use objc2_quartz_core::{CACornerMask, CAMediaTimingFunction, kCAMediaTimingFunctionEaseOut};
use serde_json::Value;

use crate::bar::{self, Act, Bar};
use crate::carry::Load;
use crate::dialogs::{self, Shown};
use crate::failed::Failed;
use crate::files;
use crate::grip::{Grip, Hold};
use crate::hotkey;
use crate::menu::{Menu, Place};
use crate::notices;
use crate::post::{self, Mail, Wait};
use crate::print::{self, Printing};
use crate::reader;
use crate::screens;
use crate::search::{self, SearchBar, Wish};
use crate::services::{self, AGENTS, BOARD, Mac};
use crate::settings::{self, Settings};
use crate::tray::Tray;
use crate::view::{TerminalView, Terminals};

/// The size of the window until it takes that of the settings.
const SIZE: NSSize = NSSize::new(900.0, 500.0);

/// How round the lower corners of the window are, as those of other windows. The upper ones are at the
/// menu bar.
const RADIUS: f64 = 10.0;

/// How long the window slides, as under Windows.
const SLIDE: f64 = 0.15;

thread_local! {
    /// The window, which lives on the main thread until Kudari ends.
    static KUDARI: OnceCell<Rc<Kudari>> = const { OnceCell::new() };
}

/// A dialog of macOS for a terminal.
enum Order {
    /// Asks for a file for its output: for what is there, or from now on.
    Save(TerminalId, bool),
    Print(TerminalId),
}

/// The dialog of macOS that shows.
enum Busy {
    Saving { _panel: Retained<NSSavePanel> },
    Printing { _printing: Retained<Printing> },
}

/// Runs `action` with the window, if it is there.
fn with(action: impl FnOnce(&Rc<Kudari>)) {
    let kudari = KUDARI.with(|cell| cell.get().cloned());
    if let Some(kudari) = kudari {
        action(&kudari);
    }
}

pub struct Kudari {
    window: Retained<Panel>,
    /// The terminals with the bar below them, which slide within the window.
    body: Retained<NSView>,
    /// It blurs what shines through the terminals.
    glass: Retained<NSVisualEffectView>,
    view: Retained<TerminalView>,
    bar: Retained<Bar>,
    /// The lower edge, and the height that the user drags it to, in percent as in the settings.
    grip: Retained<Grip>,
    dragged: Cell<Option<i32>>,
    /// It covers the terminals where a shell did not start.
    failed: Retained<Failed>,
    /// The bar for the search, and what it searches while it is open.
    search: Retained<SearchBar>,
    finder: RefCell<Option<Finder>>,
    terminals: Terminals,
    /// It tells the window that it got the keyboard or lost it.
    _delegate: Retained<Delegate>,
    /// The screen of the window, while it is open.
    screen: RefCell<String>,
    /// The number of the latest slide: one that ends after another began leaves the window to that.
    slides: Cell<u64>,
    /// The window slides up and closes after that.
    closing: Cell<bool>,
    /// How often the programs in the terminals are looked at, while a look waits.
    look: Cell<Option<Duration>>,
    /// When the terminals change by themselves next, while the window waits for that.
    tick: Cell<Option<Instant>>,
    /// The number of the latest wait: an older one that comes is no longer waited for.
    waits: Cell<u64>,
    /// What the app left to the window, which it does after what it does now.
    later: RefCell<Vec<Effect>>,
    /// The dialogs that wait, and the one that shows of them.
    dialogs: RefCell<Dialogs>,
    shown: RefCell<Option<Shown>>,
    /// How many of them showed.
    asked: Cell<u64>,
    /// The dialogs of macOS that wait, after those of the core, and the one that shows.
    orders: RefCell<VecDeque<Order>>,
    busy: RefCell<Option<Busy>>,
    /// The window with the settings, while it is open.
    settings: RefCell<Option<Rc<Settings>>>,
    /// The menu that opened last.
    menu: RefCell<Option<Rc<Menu>>>,
    /// A dialog is about to show: macOS may tell of the keyboard meanwhile, which leads here again.
    asking: Cell<bool>,
}

/// The material of macOS behind the terminals, hidden at first.
fn glass(mtm: MainThreadMarker, frame: NSRect) -> Retained<NSVisualEffectView> {
    let glass = NSVisualEffectView::initWithFrame(NSVisualEffectView::alloc(mtm), frame);
    glass.setMaterial(NSVisualEffectMaterial::UnderWindowBackground);
    glass.setBlendingMode(NSVisualEffectBlendingMode::BehindWindow);
    // Also while another program is the active one, as nearly always.
    glass.setState(NSVisualEffectState::Active);
    glass.setHidden(true);
    glass
}

impl Kudari {
    /// Opens Kudari, once for the process.
    pub fn start(mtm: MainThreadMarker) {
        post::open(|mails| {
            with(|kudari| {
                for mail in mails {
                    kudari.read(mail);
                }
                kudari.react();
            });
        });
        notices::listen(mtm);
        AGENTS.listen();
        listen(|event| post::send(Mail::Terminal(event)), &BOARD);
        let runner = Runner::new(Mac::default());
        let toggle = runner.front().toggle();
        if !hotkey::register(&toggle) {
            eprintln!("kudari: macOS refused the shortcut {toggle}");
        }
        let frame = NSRect::new(NSPoint::ZERO, SIZE);
        let window = Panel::new(mtm, frame);
        // The body slides within a view that stays, both as large as the window.
        let content = NSView::initWithFrame(NSView::alloc(mtm), frame);
        let body = NSView::initWithFrame(NSView::alloc(mtm), frame);
        let above = NSSize::new(frame.size.width, frame.size.height - bar::HEIGHT);
        let view = TerminalView::new(mtm, NSRect::new(NSPoint::new(0.0, bar::HEIGHT), above));
        let bar = Bar::new(mtm, frame.size.width);
        let sizes = NSAutoresizingMaskOptions::ViewWidthSizable | NSAutoresizingMaskOptions::ViewHeightSizable;
        view.setAutoresizingMask(sizes);
        body.setAutoresizingMask(sizes);
        let glass = glass(mtm, frame);
        glass.setAutoresizingMask(sizes);
        body.addSubview(&glass);
        body.addSubview(&view);
        body.addSubview(&bar);
        let search = SearchBar::new(mtm, frame.size.width);
        body.addSubview(&search);
        let grip = Grip::new(mtm, frame.size.width);
        body.addSubview(&grip);
        let failed = Failed::new(mtm, view.bounds());
        view.addSubview(&failed);
        content.setWantsLayer(true);
        body.setWantsLayer(true);
        if let Some(layer) = body.layer() {
            // The layer counts from below.
            layer.setMaskedCorners(CACornerMask::LayerMinXMinYCorner | CACornerMask::LayerMaxXMinYCorner);
            layer.setMasksToBounds(true);
        }
        content.addSubview(&body);
        window.setContentView(Some(&content));
        let delegate = Delegate::new(mtm);
        // For what AppKit draws in the colors of the user, as the text that is selected.
        // SAFETY: Kudari keeps the delegate for as long as it runs, and the method takes a notification.
        unsafe {
            NSNotificationCenter::defaultCenter().addObserver_selector_name_object(
                &delegate,
                sel!(colorsChanged:),
                Some(NSSystemColorsDidChangeNotification),
                None,
            );
        }
        window.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
        let terminals = Rc::new(RefCell::new(Surface::new(runner)));
        view.connect(terminals.clone());
        let kudari = Rc::new(Self {
            window,
            body,
            glass,
            view,
            bar,
            grip,
            dragged: Cell::default(),
            failed,
            search,
            finder: RefCell::default(),
            terminals,
            _delegate: delegate,
            screen: RefCell::default(),
            slides: Cell::default(),
            closing: Cell::default(),
            look: Cell::default(),
            tick: Cell::default(),
            waits: Cell::default(),
            later: RefCell::default(),
            dialogs: RefCell::default(),
            shown: RefCell::default(),
            asked: Cell::default(),
            orders: RefCell::default(),
            busy: RefCell::default(),
            settings: RefCell::default(),
            menu: RefCell::default(),
            asking: Cell::default(),
        });
        KUDARI.with(|cell| {
            let _ = cell.set(kudari.clone());
        });
        kudari.terminals.borrow_mut().runner.start();
        kudari.arranged();
        kudari.react();
        reader::watch();
    }

    /// Opens the window, as for another start of Kudari.
    pub fn reopen() {
        with(|kudari| {
            let open = kudari.terminals.borrow().runner.app().window_visible();
            if !open {
                kudari.terminals.borrow_mut().runner.toggle_window();
            }
            kudari.react();
        });
    }

    /// The screens changed: the window goes where it belongs now.
    pub fn screens_changed() {
        with(|kudari| {
            if kudari.window.isVisible() {
                kudari.place();
            }
        });
    }

    /// Writes what waits, as Kudari ends.
    pub fn ends() {
        with(|kudari| {
            let settings = kudari.settings.borrow().clone();
            if let Some(settings) = settings
                && let Ok(mut terminals) = kudari.terminals.try_borrow_mut()
            {
                settings.ends(&mut terminals);
            }
        });
        services::flush_settings();
    }

    fn read(&self, mail: Mail) {
        let mut terminals = self.terminals.borrow_mut();
        match mail {
            Mail::Terminal(event) => terminals.runner.event(event),
            Mail::HintFiles(terminal, files) => terminals.hint_files(terminal, files),
            Mail::Copy(target, text, html) => services::copy(target, &text, html.as_deref()),
            Mail::Due(Wait::Mark, number) => {
                if let Some(settings) = &*self.settings.borrow() {
                    settings.unmark(number);
                }
            }
            Mail::Due(wait, number) if number == self.waits.get() || wait == Wait::Look => match wait {
                Wait::Mark => {}
                Wait::Look => {
                    self.look.set(None);
                    terminals.poll(Instant::now());
                }
                Wait::Tick => {
                    self.tick.set(None);
                    // The next frame does what is due.
                    self.view.setNeedsDisplay(true);
                }
            },
            Mail::Look => {
                terminals.runner.theme_changed();
                self.bar.setNeedsDisplay(true);
                self.search.setNeedsDisplay(true);
            }
            Mail::Toggle => {
                // macOS keeps the keys for it from everything else, also where they are to become the
                // shortcut again.
                let keys = terminals.runner.front().toggle();
                if let Some(shown) = self.shown.borrow().as_ref().filter(|shown| shown.records()) {
                    shown.recorded(keys);
                } else {
                    terminals.runner.toggle_window();
                }
            }
            Mail::Listens => {
                let listens = reader::listens();
                if terminals.listens() != listens {
                    terminals.listen(listens);
                }
            }
            Mail::Tray => terminals.runner.tray_activated(),
            Mail::TrayMenu => {
                let menu = terminals.runner.main_menu();
                self.open_menu(&menu, None, Place::Icon);
            }
            Mail::TerminalMenu(x, y) => {
                let menu = terminals.menu((x, y), &menus::SIGNALS);
                self.open_menu(&menu, None, Place::At(x, y));
            }
            Mail::Bar(act) => {
                drop(terminals);
                self.act(act);
            }
            Mail::Search(wish) => {
                drop(terminals);
                self.wish(wish);
            }
            Mail::Settings(wish) => {
                drop(terminals);
                self.change_settings(wish);
            }
            Mail::Pick(entry, tab) => {
                let dialog = terminals.runner.pick(&entry, tab);
                drop(terminals);
                if let Some(dialog) = dialog {
                    self.ask(dialog);
                }
            }
            Mail::Answer(number, answer) => {
                // An answer can cross with the end of the agent that it is about.
                if self.shown.borrow().as_ref().is_none_or(|shown| shown.number != number) {
                    return;
                }
                self.shown.take();
                let mut dialogs = self.dialogs.borrow_mut();
                if let (Some(edited), Some(front)) = (answer.as_ref(), dialogs.front_mut()) {
                    edited.clone_into(front);
                }
                dialogs.answer(&mut terminals.runner, answer.is_some());
                drop((terminals, dialogs));
                self.dialogs_changed();
            }
            Mail::File(terminal, onwards, file) => {
                drop(terminals);
                self.busy.take();
                if let Some(file) = file {
                    driver::file_chosen(terminal, onwards, file);
                }
                self.dialogs_changed();
            }
            Mail::Agent(agent, request, promise) => {
                promise.keep(|| terminals.runner.agent_request(Some(&agent), request));
            }
            Mail::Script(call) => call(&mut terminals.runner),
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
            Mail::Dropped(x, y, load) => match load {
                Load::Files(files) => {
                    let menu = terminals.drop_files((x, y), files);
                    if let Some(menu) = menu {
                        self.open_menu(&menu, None, Place::At(x, y));
                    }
                }
                Load::Text(text) => terminals.drop_text((x, y), text),
            },
            Mail::Edge(hold) => {
                drop(terminals);
                self.drag(hold);
            }
            Mail::Again => {
                let active = terminals.active();
                if let Some(terminal) = active {
                    terminals.runner.update(|app| app.retry_start(terminal));
                }
            }
            Mail::Printed => {
                drop(terminals);
                self.busy.take();
                self.dialogs_changed();
            }
            Mail::Open => {
                if !terminals.runner.app().window_visible() {
                    terminals.runner.toggle_window();
                }
            }
            Mail::Due(..) | Mail::React => {}
        }
    }

    /// The window got the keyboard or lost it.
    fn foreground(&self, active: bool) {
        {
            let mut terminals = self.terminals.borrow_mut();
            terminals.runner.front().focus.set(active);
            if active {
                terminals.runner.focus_is_back();
                notices::seen();
            }
            terminals.set_foreground(active);
            if !active {
                terminals.runner.focus_lost();
            }
        }
        self.react();
    }

    /// Does what the app left to the window, and shows what changed.
    fn react(&self) {
        // An effect can bring AppKit to tell something that leads here again.
        let Ok(mut terminals) = self.terminals.try_borrow_mut() else {
            post::send(Mail::React);
            return;
        };
        let effects = terminals.runner.front().effects.take();
        let left: Vec<Effect> = effects
            .into_iter()
            .filter_map(|effect| terminals.show(effect))
            .collect();
        drop(terminals);
        self.later.borrow_mut().extend(left);
        loop {
            let effects = self.later.take();
            if effects.is_empty() {
                break;
            }
            for effect in effects {
                self.effect(effect);
            }
            if let Ok(mut terminals) = self.terminals.try_borrow_mut() {
                let effects = terminals.runner.front().effects.take();
                let left = effects.into_iter().filter_map(|effect| terminals.show(effect));
                self.later.borrow_mut().extend(left);
            }
        }
        self.view.refresh();
        self.wind();
        self.show_dialog();
    }

    /// The tabs, their states or the settings changed.
    fn arranged(&self) {
        let mut terminals = self.terminals.borrow_mut();
        let tabs = terminals.runner.model().tabs;
        self.bar.update(tabs, terminals.runner.settings());
        let said = self.failed.show(terminals.failed());
        let active = terminals.active();
        drop(terminals);
        if let Some(said) = said {
            reader::announce(&self.window, &said, true);
        }
        // The search is for one terminal, and ends as another one gets to the front.
        let other = self
            .finder
            .borrow()
            .as_ref()
            .is_some_and(|finder| Some(finder.terminal) != active);
        if other {
            self.close_search();
        }
    }

    /// Searches a terminal: opens the bar for that, or gives it the keyboard again.
    fn search(&self, terminal: TerminalId) {
        self.finder.borrow_mut().get_or_insert_with(|| Finder::new(terminal));
        self.show_search();
        self.search.focus();
    }

    fn close_search(&self) {
        let Some(finder) = self.finder.take() else {
            return;
        };
        self.terminals.borrow_mut().end_search(finder.terminal);
        self.show_search();
        self.window.makeFirstResponder(Some(&self.view));
    }

    /// Shows the search as it is now. The terminals have the room above it.
    fn show_search(&self) {
        let finder = self.finder.borrow();
        self.search.show(finder.as_ref());
        let below = bar::HEIGHT + if finder.is_some() { search::HEIGHT } else { 0.0 };
        let NSSize { width, height } = self.body.frame().size;
        let place = NSRect::new(NSPoint::new(0.0, below), NSSize::new(width, height - below));
        if self.view.frame() != place {
            self.view.setFrame(place);
            self.view.setNeedsDisplay(true);
        }
    }

    /// Does what the user wants of the search.
    fn wish(&self, wish: Wish) {
        if wish == Wish::Close {
            self.close_search();
            return;
        }
        if let Some(finder) = &mut *self.finder.borrow_mut() {
            let surface = &mut *self.terminals.borrow_mut();
            match wish {
                Wish::Typed(text) => finder.typed(surface, text),
                Wish::Find(way) => finder.find(surface, way),
                Wish::Switch(switch) => finder.switch(surface, switch),
                Wish::Close => {}
            }
        }
        self.show_search();
    }

    /// Opens the settings on a page, or on the one that they show.
    fn open_settings(&self, page: Option<&str>) {
        let open = self.settings.borrow().clone();
        let settings = if let Some(settings) = open {
            if let Some(page) = page {
                settings.turn(&mut self.terminals.borrow_mut(), page);
            }
            settings
        } else {
            let settings = Settings::new(&self.terminals.borrow(), page, self.view.mtm());
            let settings = Rc::new(settings);
            self.settings.replace(Some(settings.clone()));
            settings
        };
        // The window goes below them.
        if self.window.isVisible() {
            self.place();
        }
        settings.present();
    }

    /// Does what the user wants in the settings.
    fn change_settings(&self, wish: settings::Wish) {
        let Some(settings) = self.settings.borrow().clone() else {
            return;
        };
        match wish {
            settings::Wish::Closed => {
                settings.ends(&mut self.terminals.borrow_mut());
                self.settings.take();
                settings.closed();
                if self.window.isVisible() {
                    self.place();
                } else {
                    self.closed();
                }
            }
            settings::Wish::Leave if !settings.searches() => settings.close(),
            wish => settings.hear(wish, &mut self.terminals.borrow_mut()),
        }
    }

    /// Runs the shortcut of a key while the search has the keyboard.
    fn shortcut(&self, event: &NSEvent) -> bool {
        self.search.has_keys() && self.view.shortcut_beside(event)
    }

    /// Does what the user wants of the bar.
    fn act(&self, act: Act) {
        let mut terminals = self.terminals.borrow_mut();
        let runner = &mut terminals.runner;
        match act {
            Act::Trigger(name, on) => runner.trigger(name, on),
            Act::EndAgents => runner.update(App::revoke_agents),
            Act::Raise(session) => runner.update(|app| app.raise(session)),
            Act::Close(session) => runner.trigger_for(session, "close-session", false),
            Act::Rename(session) => {
                drop(terminals);
                self.rename(session);
            }
            Act::Move(session, target) => runner.update(|app| app.drop_tab(session, target)),
            Act::Turn(by) => {
                for _ in 0..by.abs() {
                    runner.update(if by > 0 {
                        App::select_next_tab
                    } else {
                        App::select_previous_tab
                    });
                }
            }
            Act::TabMenu(session, point) => {
                self.open_menu(&runner.tab_menu(session), Some(session), self.place_of(point));
            }
            Act::SessionMenu(point) => self.open_menu(&runner.session_menu(), None, self.place_of(point)),
            Act::MainMenu(point) => self.open_menu(&runner.main_menu(), None, self.place_of(point)),
        }
    }

    /// A point of the bar as the place of a menu.
    fn place_of(&self, point: NSPoint) -> Place {
        let NSPoint { x, y } = self.bar.convertPoint_toView(point, Some(&self.view));
        Place::At(x, y)
    }

    fn rename(&self, session: SessionId) {
        let dialog = Dialog::rename(&mut self.terminals.borrow_mut().runner, session);
        self.ask(dialog);
    }

    /// Opens a menu of the core, in the one of a tab for that `tab`, once the window did all it does
    /// now.
    fn open_menu(&self, menu: &Value, tab: Option<SessionId>, place: Place) {
        let menu = Menu::new(menu, tab, place, services::store(), self.view.mtm());
        self.menu.replace(Some(Rc::new(menu)));
        let opens = RcBlock::new(|| with(|kudari| kudari.show_menu()));
        // An open menu leaves its caller waiting. What the terminals report comes through the main
        // queue, which waits for its own work to end: so the run loop opens the menu, and the
        // terminals go on below it.
        // SAFETY: the block has nothing with it, and runs on the main thread.
        unsafe { NSRunLoop::mainRunLoop().performBlock(&opens) };
    }

    /// Shows the menu that opened last, and returns when it is closed again. Nothing may be borrowed
    /// meanwhile.
    fn show_menu(&self) {
        let Some(menu) = self.menu.borrow().clone() else {
            return;
        };
        if menu.place == Place::Icon {
            let icon = {
                let terminals = self.terminals.borrow();
                let tray = terminals.runner.front().tray.borrow();
                tray.as_ref().map(Tray::icon)
            };
            if let Some(icon) = icon {
                menu.pop_up_below(&icon);
            }
        } else if self.window.isVisible() {
            menu.pop_up(&self.view);
        }
    }

    /// Asks the user, in the window, which opens for that.
    fn ask(&self, dialog: Dialog) {
        let mut terminals = self.terminals.borrow_mut();
        self.dialogs.borrow_mut().open(&mut terminals.runner, dialog);
        if !terminals.runner.app().window_visible() {
            terminals.runner.toggle_window();
        }
    }

    /// Asks with a dialog of macOS, in the window as well.
    fn order(&self, order: Order) {
        self.orders.borrow_mut().push_back(order);
        self.dialogs_changed();
        let mut terminals = self.terminals.borrow_mut();
        if !terminals.runner.app().window_visible() {
            terminals.runner.toggle_window();
        }
    }

    /// The window stays open while a dialog shows or waits.
    fn dialogs_changed(&self) {
        let open =
            self.dialogs.borrow().front().is_some() || self.busy.borrow().is_some() || !self.orders.borrow().is_empty();
        self.terminals.borrow_mut().runner.set_dialog(open);
    }

    /// Shows the next dialog of macOS that waits.
    fn show_order(&self) {
        let Some(order) = self.orders.borrow_mut().pop_front() else {
            return;
        };
        let mtm = self.view.mtm();
        self.asking.set(true);
        NSApplication::sharedApplication(mtm).activate();
        let busy = match order {
            Order::Save(terminal, onwards) => {
                let title = action_title(if onwards { "auto-save" } else { "file_save_as" });
                let folder = App::folder_of(terminal, &driver::Terminals { has_focus: false });
                let then = move |file| post::send(Mail::File(terminal, onwards, file));
                let panel = files::save(&self.window, &title, folder.as_deref(), then, mtm);
                Some(Busy::Saving { _panel: panel })
            }
            // Its terminal may be gone by now.
            Order::Print(terminal) => terminal::backend(terminal).map(|backend| {
                let printing = print::ask(&self.window, backend.full_text(), || post::send(Mail::Printed), mtm);
                Busy::Printing { _printing: printing }
            }),
        };
        *self.busy.borrow_mut() = busy;
        self.asking.set(false);
        self.dialogs_changed();
    }

    /// Shows the dialog that waits first, once none shows and the window is open.
    fn show_dialog(&self) {
        let shows = self.shown.borrow().is_some() || self.busy.borrow().is_some() || self.asking.get();
        if shows || !self.window.isVisible() {
            return;
        }
        let Some(dialog) = self.dialogs.borrow().front().cloned() else {
            self.show_order();
            return;
        };
        self.asking.set(true);
        // A field of the dialog takes the keyboard only while Kudari is the active program.
        NSApplication::sharedApplication(self.view.mtm()).activate();
        let number = self.asked.get() + 1;
        self.asked.set(number);
        let shown = dialogs::show(&dialog, number, &self.window);
        *self.shown.borrow_mut() = Some(shown);
        self.asking.set(false);
    }

    fn effect(&self, effect: Effect) {
        match effect {
            Effect::WindowVisible(true) => self.show(),
            Effect::WindowVisible(false) => self.hide(),
            Effect::Fullscreen(_) | Effect::UpdateWorkArea | Effect::PublishSettings => {
                self.arranged();
                if let Some(settings) = &*self.settings.borrow() {
                    settings.refresh(&self.terminals.borrow());
                }
                if self.window.isVisible() {
                    self.place();
                }
            }
            Effect::Publish | Effect::UpdateActions => self.arranged(),
            Effect::Refocus => self.window.makeKeyAndOrderFront(None),
            Effect::Focus(_) => {
                self.window.makeFirstResponder(Some(&self.view));
            }
            Effect::Ask(question) => self.ask(Dialog::Question(question)),
            Effect::RenameTab(session) => self.rename(session),
            Effect::Terminal {
                terminal,
                command: TerminalCommand::AdjustHistory,
            } => self.ask(Dialog::history(terminal)),
            Effect::Terminal {
                terminal,
                command: TerminalCommand::SaveOutput,
            } => self.order(Order::Save(terminal, false)),
            Effect::Terminal {
                terminal,
                command: TerminalCommand::AutoSave(true),
            } => self.order(Order::Save(terminal, true)),
            Effect::Terminal {
                terminal,
                command: TerminalCommand::Print,
            } => self.order(Order::Print(terminal)),
            Effect::TerminalAction { terminal, action } => {
                let way = match action.as_str() {
                    "edit_find" => None,
                    "edit_find_next" => Some(Way::Forwards),
                    "edit_find_prev" => Some(Way::Backwards),
                    _ => return,
                };
                let open = self.finder.borrow().is_some();
                match way.filter(|_| open) {
                    Some(way) => self.wish(Wish::Find(way)),
                    None => self.search(terminal),
                }
            }
            Effect::OpenSettings(page) => self.open_settings(page),
            Effect::OpenMenu => {
                let menu = self.terminals.borrow().runner.main_menu();
                self.open_menu(&menu, None, self.place_of(self.bar.main_menu_place()));
            }
            Effect::OpenTabMenu(session) => {
                let menu = self.terminals.borrow_mut().runner.tab_menu(session);
                self.open_menu(&menu, Some(session), self.place_of(self.bar.menu_place(session)));
            }
            Effect::Quit => {
                Self::ends();
                NSApplication::sharedApplication(self.view.mtm()).terminate(None);
            }
            Effect::FirstRun => {
                let welcome = Welcome::new(self.terminals.borrow().runner.front());
                self.ask(Dialog::Welcome(welcome));
            }
            Effect::AskAgent(agent) => AGENTS.find(agent, |agent, caller| post::send(Mail::Asks(agent, caller))),
            Effect::CloseAgentQuestion => {
                self.dialogs
                    .borrow_mut()
                    .withdraw_agent(&mut self.terminals.borrow_mut().runner);
                let shown = self.shown.borrow_mut().take_if(|shown| shown.about_agent);
                if let Some(shown) = shown {
                    shown.close(&self.window);
                }
                self.dialogs_changed();
            }
            Effect::AgentAccess(access) => self.bar.show_agents(access),
            // The terminals did their part.
            _ => {}
        }
    }

    /// The user drags the lower edge, or let go of it. The settings get the height once, at the end;
    /// until then, the programs keep their size.
    fn drag(&self, hold: Hold) {
        match hold {
            Hold::At(edge) => {
                let screen = screens::named(self.view.mtm(), &self.screen.borrow());
                let Some(area) = screen.map(|screen| screen.visibleFrame()) else {
                    return;
                };
                self.terminals.borrow_mut().drag_edge(true);
                let bottom = area.origin.y + area.size.height - edge;
                let height = Some(Values::height_to(bottom, area.size.height as i32));
                if self.dragged.replace(height) != height {
                    self.place();
                }
            }
            Hold::Gone => {
                let height = self.dragged.take();
                let mut terminals = self.terminals.borrow_mut();
                if let Some(height) = height {
                    terminals.runner.set_height(height);
                }
                terminals.drag_edge(false);
            }
        }
    }

    /// Opens the window where it belongs, sliding down where the app wants that.
    fn show(&self) {
        let opening = !self.window.isVisible() || self.closing.replace(false);
        let app = NSApplication::sharedApplication(self.view.mtm());
        if app.isHidden() {
            app.unhideWithoutActivation();
        }
        self.place();
        self.body.setFrameOrigin(NSPoint::ZERO);
        // A slide up that has not ended yet stops here.
        self.slides.set(self.slides.get() + 1);
        self.window.makeKeyAndOrderFront(None);
        let slides = {
            let mut terminals = self.terminals.borrow_mut();
            terminals.runner.after_show();
            let front = terminals.runner.front();
            front.slides.take() && front.animates()
        };
        self.dress();
        if opening && slides {
            self.slide(true);
        }
    }

    /// Closes the window, sliding up unless the user wants less motion.
    fn hide(&self) {
        if !self.window.isVisible() {
            return;
        }
        // The menu of the icon may be what took the keyboard, for which the window closes.
        if let Some(menu) = &*self.menu.borrow()
            && menu.place != Place::Icon
        {
            menu.close();
        }
        if self.terminals.borrow().runner.front().animates() {
            self.closing.set(true);
            self.slide(false);
        } else {
            self.window.orderOut(None);
            self.closed();
        }
    }

    /// The window closed. Where a dialog or the settings made Kudari the active program, the one before
    /// gets the keyboard back, unless the settings are still open.
    fn closed(&self) {
        let app = NSApplication::sharedApplication(self.view.mtm());
        if app.isActive() && self.settings.borrow().is_none() {
            app.hide(None);
        }
    }

    /// Lets the terminals slide down into the window from its top edge, or up out of it, which then
    /// closes. The window stays where it is: sliding itself, it would cross the menu bar and a
    /// screen above its own.
    fn slide(&self, down: bool) {
        let number = self.slides.get() + 1;
        self.slides.set(number);
        let height = self.body.frame().size.height;
        // The container counts from the bottom: above its top, the view is outside.
        let (from, to) = if down { (height, 0.0) } else { (0.0, height) };
        self.body.setFrameOrigin(NSPoint::new(0.0, from));
        let body = self.body.clone();
        let changes = RcBlock::new(move |context: std::ptr::NonNull<NSAnimationContext>| {
            // SAFETY: AppKit passes the context of the group, which lives while the block runs.
            let context = unsafe { context.as_ref() };
            context.setDuration(SLIDE);
            // SAFETY: a name that Core Animation gives.
            let ease = unsafe { kCAMediaTimingFunctionEaseOut };
            context.setTimingFunction(Some(&CAMediaTimingFunction::functionWithName(ease)));
            body.animator().setFrameOrigin(NSPoint::new(0.0, to));
        });
        let ended = RcBlock::new(move || {
            with(|kudari| {
                // Another slide began meanwhile, or the window showed again.
                if kudari.slides.get() != number {
                    return;
                }
                if down {
                    // It is that of what the window shows, which was not all here before.
                    kudari.window.invalidateShadow();
                    return;
                }
                kudari.closing.set(false);
                kudari.window.orderOut(None);
                kudari.body.setFrameOrigin(NSPoint::ZERO);
                kudari.closed();
            });
        });
        NSAnimationContext::runAnimationGroup_completionHandler(&changes, Some(&ended));
    }

    /// Puts the window where the settings want it: at the top of the screen under the pointer or of
    /// the one they name, below the menu bar, or over all of the screen.
    fn place(&self) {
        let mtm = self.view.mtm();
        let (screen, wanted, level) = {
            let terminals = self.terminals.borrow();
            let runner = &terminals.runner;
            let settings = runner.settings();
            // An open window stays on its screen while the settings name none.
            let stays = (self.window.isVisible() && settings.screen == 0)
                .then(|| screens::named(mtm, &self.screen.borrow()))
                .flatten();
            let Some(screen) = stays
                .or_else(|| screens::named(mtm, &work_area(runner.front(), settings.screen).output))
                .or_else(|| screens::main(mtm))
            else {
                return;
            };
            let fullscreen = runner.app().fullscreen();
            let wanted = if fullscreen {
                screen.frame()
            } else {
                let area = screen.visibleFrame();
                let height = self.dragged.get().unwrap_or(settings.height);
                let (left, width, height) = settings.place(height, (area.size.width as i32, area.size.height as i32));
                screens::frame(area, left, width, height)
            };
            let level = {
                if fullscreen {
                    NSStatusWindowLevel
                } else if settings.keep_above && self.settings.borrow().is_none() {
                    NSFloatingWindowLevel
                } else {
                    NSNormalWindowLevel
                }
            };
            (screen, wanted, level)
        };
        *self.screen.borrow_mut() = screens::name(&screen);
        self.window.setLevel(level);
        self.dress();
        if self.window.frame() != wanted {
            self.window.setFrame_display(wanted, true);
        }
    }

    /// Rounds the window, unless it fills the screen, and blurs what is behind where the settings want
    /// that.
    fn dress(&self) {
        let (fullscreen, blurs) = {
            let terminals = self.terminals.borrow();
            let runner = &terminals.runner;
            (runner.app().fullscreen(), runner.front().blurs.get())
        };
        self.glass.setHidden(!blurs);
        self.grip.setHidden(fullscreen);
        if let Some(layer) = self.body.layer() {
            layer.setCornerRadius(if fullscreen { 0.0 } else { RADIUS });
        }
        self.window.invalidateShadow();
    }

    /// Waits for the next look at the programs in the terminals, and for what is due next.
    fn wind(&self) {
        let (interval, due) = {
            let terminals = self.terminals.borrow();
            let due = terminals.next(Instant::now()).filter(|_| self.window.isVisible());
            (terminals.runner.poll_interval(), due)
        };
        if self.look.get().is_none() {
            self.look.set(Some(interval));
            post::later(interval, Wait::Look, 0);
        }
        if self.tick.get() == due {
            return;
        }
        self.tick.set(due);
        if let Some(due) = due {
            let number = self.waits.get() + 1;
            self.waits.set(number);
            post::later(due.saturating_duration_since(Instant::now()), Wait::Tick, number);
        }
    }
}

define_class!(
    // SAFETY: `NSObject` has no rules for its subclasses, and this one has no `Drop`.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    struct Delegate;

    // SAFETY: nothing of it has rules.
    unsafe impl NSObjectProtocol for Delegate {}

    impl Delegate {
        #[unsafe(method(colorsChanged:))]
        fn colors_changed(&self, _: &NSNotification) {
            post::send(Mail::Look);
        }
    }

    // SAFETY: the methods have the types of the protocol.
    unsafe impl NSWindowDelegate for Delegate {
        #[unsafe(method(windowDidBecomeKey:))]
        fn window_did_become_key(&self, _: &NSNotification) {
            with(|kudari| kudari.foreground(true));
        }

        #[unsafe(method(windowDidResignKey:))]
        fn window_did_resign_key(&self, _: &NSNotification) {
            with(|kudari| kudari.foreground(false));
        }
    }
);

impl Delegate {
    fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(());
        // SAFETY: the initializer of `NSObject`.
        unsafe { msg_send![super(this), init] }
    }
}

define_class!(
    /// A panel without a frame that takes the keyboard, which one without a frame does not by itself.
    // SAFETY: `NSPanel` has no rules for its subclasses, and this one has no `Drop`.
    #[unsafe(super(NSPanel, NSWindow, NSResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    struct Panel;

    // SAFETY: nothing of it has rules.
    unsafe impl NSObjectProtocol for Panel {}

    impl Panel {
        #[unsafe(method(canBecomeKeyWindow))]
        fn can_become_key_window(&self) -> bool {
            true
        }

        #[unsafe(method(sendEvent:))]
        fn send_event(&self, event: &NSEvent) {
            let mut runs = false;
            if event.r#type() == NSEventType::KeyDown {
                with(|kudari| runs = kudari.shortcut(event));
            }
            if !runs {
                // SAFETY: the method of `NSWindow` with its type.
                let _: () = unsafe { msg_send![super(self), sendEvent: event] };
            }
        }
    }
);

impl Panel {
    fn new(mtm: MainThreadMarker, frame: NSRect) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(());
        let style = NSWindowStyleMask::Borderless | NSWindowStyleMask::NonactivatingPanel;
        // SAFETY: the initializer of `NSPanel` with a style that it knows.
        let panel: Retained<Self> = unsafe {
            msg_send![super(this), initWithContentRect: frame, styleMask: style, backing: NSBackingStoreType::Buffered, defer: false]
        };
        // SAFETY: Kudari keeps the panel for as long as it runs.
        unsafe { panel.setReleasedWhenClosed(false) };
        // The app decides when the window closes, not that another program becomes active.
        panel.setHidesOnDeactivate(false);
        // One without a frame is no window for VoiceOver by itself, and nothing shows its name.
        panel.setTitle(&NSString::from_str("Kudari"));
        // SAFETY: a name that AppKit gives.
        panel.setAccessibilitySubrole(Some(unsafe { NSAccessibilityStandardWindowSubrole }));
        panel.setBecomesKeyOnlyIfNeeded(false);
        // On every desktop and over programs that fill a screen, but not among the windows that
        // Mission Control and the keys for the next window go through.
        panel.setCollectionBehavior(
            NSWindowCollectionBehavior::CanJoinAllSpaces
                | NSWindowCollectionBehavior::FullScreenAuxiliary
                | NSWindowCollectionBehavior::Transient
                | NSWindowCollectionBehavior::IgnoresCycle,
        );
        // What the terminals leave free while they slide shows what is behind.
        panel.setOpaque(false);
        panel.setBackgroundColor(Some(&NSColor::clearColor()));
        panel.setHasShadow(true);
        panel.setAnimationBehavior(NSWindowAnimationBehavior::None);
        panel
    }
}
