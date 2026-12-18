// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! An interface with only what is a must, in which Kudari has to work: the template for one on
//! another desktop, and what every desktop gets that offers nothing more. A real shell runs in
//! it. A test binary of its own, as the terminals of a process have one listener.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, reason = "a test")]

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use kudari_core::app::{App, Effect};
use kudari_core::atlas::{Area, Raster, Spot};
use kudari_core::badge::{Lettering, Letters, Sign};
use kudari_core::canvas::Glyphs;
use kudari_core::colors;
use kudari_core::fonts::{Face, Fonts, Piece, Source};
use kudari_core::frames::Look;
use kudari_core::input::{Key, Modifiers};
use kudari_core::menus::States;
use kudari_core::pane::{At, Geometry, Pane};
use kudari_core::quads::{Layer, Quads};
use kudari_core::runner::{Event, Front, Runner, listen};
use kudari_core::screen::{Screen, Shown};
use kudari_core::services::{
    Clipboard, Desktop, Features, GlobalShortcut, Notifications, Screens, Selection, Startup, Themes, Window,
};
use kudari_core::sessions::TerminalId;
use kudari_core::settings::Store;
use kudari_core::shells;
use kudari_core::terminal::{self, Report};
use kudari_core::view::Physical;

struct Board(Mutex<String>);

static BOARD: Board = Board(Mutex::new(String::new()));

impl Clipboard for Board {
    fn copy(&self, text: &str, _: Selection) {
        text.clone_into(&mut self.0.lock().unwrap_or_else(PoisonError::into_inner));
    }

    fn paste(&self, _: Selection) -> String {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }
}

#[derive(Default)]
struct Table(RefCell<HashMap<String, String>>);

impl Store for Table {
    fn read(&self, _: &str, key: &str, default: &str) -> String {
        self.0.borrow().get(key).cloned().unwrap_or_else(|| default.to_owned())
    }

    fn write(&self, _: &str, key: &str, value: &str) {
        self.0.borrow_mut().insert(key.to_owned(), value.to_owned());
    }
}

/// The interface: it notes what it has to show.
#[derive(Default)]
struct Smallest {
    store: Table,
    focus: Cell<bool>,
    tray: Cell<bool>,
    shown: RefCell<VecDeque<Effect>>,
}

impl Front for Smallest {
    fn store(&self) -> &dyn Store {
        &self.store
    }

    fn has_focus(&self) -> bool {
        self.focus.get()
    }

    fn show(&self, effect: Effect) {
        self.shown.borrow_mut().push_back(effect);
    }
}

impl Clipboard for Smallest {
    fn copy(&self, text: &str, target: Selection) {
        BOARD.copy(text, target);
    }

    fn paste(&self, source: Selection) -> String {
        BOARD.paste(source)
    }
}

impl Window for Smallest {
    fn set_tray_visible(&self, visible: bool) {
        self.tray.set(visible);
    }
}

impl Desktop for Smallest {
    fn open_url(&self, _: &str) {}
}

// Everything else is the fallback of the core.
impl Notifications for Smallest {}
impl Themes for Smallest {}
impl Screens for Smallest {}
impl GlobalShortcut for Smallest {}
impl Startup for Smallest {}
impl Features for Smallest {}

/// A font whose glyphs are blocks.
struct Blocks;

impl Source for Blocks {
    type Font = ();

    fn font(&self, _: Face) -> Option<()> {
        Some(())
    }

    fn glyph(&self, (): &(), character: char) -> Option<u32> {
        Some(character.into())
    }

    fn shape(&self, _: Face, _: &str) -> Vec<Piece<()>> {
        Vec::new()
    }

    fn same(&self, (): &(), (): &()) -> bool {
        true
    }

    fn corrects(&self, (): &(), _: f64) -> bool {
        false
    }

    fn raster(&self, (): &(), _: u32, _: Spot) -> Raster {
        Raster {
            left: 0,
            top: -12,
            width: 8,
            pixels: vec![u32::MAX; 8 * 14],
            own_colors: false,
        }
    }

    fn raster_text(&self, _: Face, _: &str, _: Spot) -> Raster {
        Raster::default()
    }
}

impl Letters for Blocks {
    fn size(&self, _: &Lettering, text: &str) -> (f64, f64) {
        (text.len() as f64 * 10.0, 20.0)
    }

    fn draw(&self, _: &Sign, room: Area, _: f64) -> Vec<u32> {
        vec![u32::MAX; (room.width * room.height) as usize]
    }
}

/// The window around one terminal.
struct Desk {
    runner: Runner<Smallest>,
    events: Receiver<Event>,
    terminal: TerminalId,
    pane: Pane,
    place: Geometry,
    screen: Screen,
    glyphs: Glyphs<Blocks>,
}

impl Desk {
    fn take(&self) -> Vec<Effect> {
        self.runner.front().shown.borrow_mut().drain(..).collect()
    }

    /// Runs `action` on the terminal as a key or the mouse does.
    fn act(&mut self, action: impl FnOnce(&mut Pane, &At)) {
        let at = At {
            terminal: self.terminal,
            keyboard: self.runner.app().accepts_keyboard(self.terminal),
            geometry: self.place,
            services: self.runner.front(),
        };
        action(&mut self.pane, &at);
    }

    fn type_text(&mut self, text: &str) {
        for character in text.chars() {
            let key = match character {
                '\r' => Key::Return,
                other => Key::Character(other.to_ascii_uppercase()),
            };
            self.act(|pane, at| {
                pane.key(at, key, Physical::default(), Modifiers::NONE, &character.to_string());
            });
        }
    }

    fn text(&self) -> String {
        terminal::backend(self.terminal).map_or_default(|backend| backend.full_text())
    }

    /// Draws a frame, and gives how many corners of glyphs it has.
    fn frame(&mut self) -> usize {
        self.runner.painted(self.terminal);
        let backend = terminal::backend(self.terminal).unwrap();
        let shown = Shown {
            look: Look {
                place: self.place,
                ascent: 15.0,
                bold_intense: false,
                focused: true,
            },
            options: &terminal::options().unwrap(),
            scheme: &colors::active(),
            badge: None,
            cursor_hidden: false,
            hints: false,
            opaque: true,
            most: 4096,
        };
        self.screen.forget();
        let drawn = self
            .screen
            .draw(|| backend.lock(), &mut self.pane, &mut self.glyphs, &shown);
        assert!(drawn.ready);
        let quads: &mut Quads = self.screen.quads();
        (0..quads.bands(Layer::Glyphs))
            .filter_map(|band| {
                let room = quads.room(Layer::Glyphs, band, 0)?;
                let mut corners = vec![0; room * 6];
                quads.write(Layer::Glyphs, band, &mut corners, true);
                Some(
                    corners
                        .as_chunks::<6>()
                        .0
                        .iter()
                        .filter(|corner| **corner != [0; 6])
                        .count(),
                )
            })
            .sum()
    }

    /// Handles what the terminals report until `done`.
    fn until(&mut self, what: &str, done: impl Fn(&Self) -> bool) {
        let end = Instant::now() + Duration::from_secs(20);
        while !done(self) {
            assert!(Instant::now() < end, "timeout: {what}\n{}", self.text());
            if let Ok(event) = self.events.recv_timeout(Duration::from_millis(50)) {
                self.runner.event(event);
                self.runner.painted(self.terminal);
            }
        }
    }
}

fn start() -> Desk {
    let (sender, events) = channel();
    let sender = Mutex::new(sender);
    listen(
        move |event| {
            let _ = sender.lock().unwrap_or_else(PoisonError::into_inner).send(event);
        },
        &BOARD,
    );
    let front = Smallest::default();
    for (key, value) in [
        ("FirstRun", "false"),
        ("OpenAfterStart", "true"),
        ("KeepOpen", "false"),
        ("ShowSystrayIcon", "false"),
    ] {
        front.store.write("", key, value);
    }
    if cfg!(unix) {
        front.store.write("", "Command", "/bin/sh");
    }
    front.tray.set(true);
    let mut runner = Runner::new(front);
    assert!(
        !runner.front().tray.get(),
        "no icon from the start, as the settings have it"
    );
    runner.start();
    assert!(runner.front().shown.borrow().contains(&Effect::WindowVisible(true)));
    runner.front().focus.set(true);
    runner.after_show();
    runner.set_geometry(900, 420, 9.0, 20.0);
    let model = runner.model();
    assert!(model.failed_starts.is_empty(), "{:?}", model.failed_starts);
    let (layout, terminal) = model.layout.expect("a terminal");
    let (_, rect) = *layout.terminals.first().unwrap();
    Desk {
        runner,
        events,
        terminal,
        pane: Pane::default(),
        place: Geometry {
            width: rect.width.into(),
            height: rect.height.into(),
            cell_width: 9.0,
            cell_height: 20.0,
            pixel_ratio: 1.0,
        },
        screen: Screen::default(),
        glyphs: Glyphs::new(Fonts::new(Blocks)),
    }
}

#[test]
fn kudari_works_on_a_desktop_with_only_what_is_a_must() {
    let mut desk = start();

    // Keys arrive, and the answer shows.
    desk.until("the prompt", |desk| !desk.text().trim().is_empty());
    let before = desk.frame();
    desk.type_text("echo o''k-$((6*7))\r");
    desk.until("the output", |desk| desk.text().contains("ok-42"));
    assert!(desk.frame() > before, "the output is drawn");

    // Without a window that shows, nothing asks for frames.
    desk.take();
    desk.runner.toggle_window();
    assert!(desk.take().contains(&Effect::WindowVisible(false)));
    desk.runner.toggle_window();
    assert!(desk.take().contains(&Effect::WindowVisible(true)));
    desk.runner.after_show();

    // A locked keyboard takes nothing, also not by pasting.
    BOARD.copy("locked", Selection::Clipboard);
    let locked = |desk: &Desk| desk.runner.action_states().state("toggle-session-keyboard-input").0;
    assert!(!locked(&desk));
    desk.runner.trigger("toggle-session-keyboard-input", true);
    assert!(locked(&desk), "a menu that opens now shows it");
    let terminal = desk.terminal;
    assert!(!desk.runner.app().accepts_keyboard(terminal));
    desk.runner.paste(terminal, Selection::Clipboard);
    desk.runner.trigger("toggle-session-keyboard-input", false);
    desk.type_text("echo un''locked\r");
    desk.until("the unlocked keyboard", |desk| {
        desk.text().lines().any(|line| line.trim() == "unlocked")
    });

    paste_asks_first(&mut desk);

    // Without notifications, the interface gets the text to show it itself.
    desk.take();
    let notice = Effect::Notify {
        event: "bell",
        text: "Bell".into(),
    };
    desk.runner.update(|_| vec![notice.clone()]);
    assert_eq!(desk.take(), [notice]);

    menus_show_and_choose(&mut desk);

    // A setting applies at once, and so do other colors of the desktop.
    desk.take();
    desk.runner.set_setting("Width", "70");
    assert!(desk.take().contains(&Effect::PublishSettings));
    assert_eq!(desk.runner.settings().width, 70);
    desk.runner.set_setting("NoSuchSetting", "1");
    assert_eq!(desk.take(), []);
    desk.runner.theme_changed();
    assert!(desk.take().contains(&Effect::PublishSettings));

    output_waits_for_the_frame(&mut desk);
    signals_reach_the_program(&mut desk);

    tabs_come_and_go(&mut desk);
}

/// What the menus show about the terminal, and the sizes that they offer.
fn menus_show_and_choose(desk: &mut Desk) {
    let state = |desk: &Desk, name: &str| desk.runner.action_states().state(name);
    assert_eq!(state(desk, "edit_find"), (false, true), "an action without a state");

    let keeps = desk.runner.settings().keep_open;
    assert_eq!(state(desk, "keep-open"), (keeps, true));
    desk.runner.trigger("keep-open", !keeps);
    assert_eq!(state(desk, "keep-open"), (!keeps, true));
    desk.runner.trigger("keep-open", keeps);

    let backend = terminal::backend(desk.terminal).unwrap();
    assert!(!state(desk, "auto-save").0);
    *backend.auto_save.lock().unwrap() = Some("output.txt".into());
    assert!(state(desk, "auto-save").0);
    *backend.auto_save.lock().unwrap() = None;

    desk.take();
    desk.runner.choose("width", 80);
    assert_eq!(desk.runner.settings().width, 80);
    assert!(desk.take().contains(&Effect::PublishSettings));
    desk.runner.choose("height", 40);
    assert_eq!((desk.runner.settings().width, desk.runner.settings().height), (80, 40));
}

/// A terminal whose frame has not come yet tells of no further output, and one that nobody sees
/// only tells with each poll: output faster than the screen must not flood the interface.
fn output_waits_for_the_frame(desk: &mut Desk) {
    let terminal = desk.terminal;
    let backend = terminal::backend(terminal).unwrap();
    let wakes = |desk: &Desk| {
        let wait = Duration::from_millis(300);
        std::iter::from_fn(|| desk.events.recv_timeout(wait).ok())
            .filter(|event| matches!(event, Event::Report(_, Report::Output(_))))
            .collect::<Vec<_>>()
    };
    let more = |desk: &mut Desk| {
        desk.type_text("x");
        let reports = wakes(desk);
        let count = reports.len();
        for report in reports {
            desk.runner.event(report);
        }
        count
    };
    desk.runner.model();
    wakes(desk);
    desk.runner.painted(terminal);
    assert_eq!(more(desk), 1, "the echo asks for a frame");
    assert_eq!(more(desk), 0, "which is still to come");
    desk.runner.painted(terminal);
    assert_eq!(more(desk), 1);
    desk.runner.painted(terminal);

    desk.runner.toggle_window();
    assert!(!desk.runner.app().window_visible());
    assert_eq!(more(desk), 1, "nobody sees it");
    assert_eq!(more(desk), 0);
    desk.runner.poll();
    assert_eq!(more(desk), 1, "once for each poll");
    desk.runner.toggle_window();
    desk.runner.after_show();
    desk.runner.poll();
    backend.write_user_input(vec![0x15]);
}

/// A signal of the menu goes to the program, and is no size of the window.
fn signals_reach_the_program(desk: &mut Desk) {
    let size = (desk.runner.settings().width, desk.runner.settings().height);
    if cfg!(unix) {
        desk.type_text("trap 'echo got''-it' USR1; echo tr''apped\r");
        desk.until("the trap", |desk| desk.text().contains("trapped"));
        desk.runner.choose("signal", 10);
        // The shell runs the trap once it goes on.
        desk.type_text("\r");
        desk.until("the signal", |desk| desk.text().contains("got-it"));
    }
    desk.runner.choose("signal", 99);
    assert_eq!((desk.runner.settings().width, desk.runner.settings().height), size);
}

/// Text whose lines would run is asked about first, where the shell has no brackets for it. The
/// window stays open meanwhile, though the question takes its focus, and closes again with the
/// focus once the question has its answer.
fn paste_asks_first(desk: &mut Desk) {
    let terminal = desk.terminal;
    if cfg!(unix) {
        // A program without brackets in a shell that has them.
        desk.type_text("while read -r line; do eval \"$line\"; done\r");
        desk.until("a program without brackets", |_| {
            !terminal::backend(terminal).unwrap().bracketed_paste()
        });
    } else if terminal::backend(terminal).unwrap().bracketed_paste() {
        return;
    }
    BOARD.copy("echo pa''sted\n", Selection::Clipboard);
    desk.take();
    desk.runner.paste(terminal, Selection::Clipboard);
    let question = desk.take().into_iter().find_map(|effect| match effect {
        Effect::Ask(question) => Some(question),
        _ => None,
    });
    desk.runner.front().focus.set(false);
    desk.runner.focus_lost();
    desk.runner.focus_lost();
    assert!(desk.runner.app().window_visible());
    desk.runner.front().focus.set(true);
    desk.runner.answer(question.expect("a question").id, true);
    desk.until("the pasted command", |desk| {
        desk.text().lines().any(|line| line.trim() == "pasted")
    });
    if cfg!(unix) {
        terminal::backend(terminal).unwrap().write_user_input(vec![4]);
    }
    // The first loss of the focus still belongs to the question.
    desk.runner.front().focus.set(false);
    desk.runner.focus_lost();
    desk.runner.focus_lost();
    assert!(!desk.runner.app().window_visible());
    desk.runner.front().focus.set(true);
    desk.runner.toggle_window();
    desk.runner.after_show();
}

/// A second tab, the end of its shell, and a window that closes as it loses the focus.
fn tabs_come_and_go(desk: &mut Desk) {
    desk.runner.add_session(None);
    let model = desk.runner.model();
    assert_eq!(model.tabs.len(), 2);
    let second = model.layout.unwrap().1;
    assert_ne!(second, desk.terminal);
    terminal::backend(second).unwrap().write_user_input(b"exit\r".to_vec());
    desk.until("the end of the second shell", |_| terminal::backend(second).is_none());
    assert_eq!(desk.runner.model().tabs.len(), 1);

    // A tab with another shell than that of the settings, where there is a choice.
    if let Some(shell) = shells::installed().iter().find(|shell| shell.id == "cmd") {
        desk.runner.add_session(Some(&shell.id));
        let third = desk.runner.model().layout.unwrap().1;
        let text = move || terminal::backend(third).map_or_default(|backend| backend.full_text());
        desk.until("cmd", |_| text().contains("Microsoft Windows ["));
        desk.runner.update(|app| app.close_terminal(third));
    }

    desk.take();
    desk.runner.update(App::dialog_closed);
    desk.runner.focus_lost();
    desk.runner.front().focus.set(false);
    desk.runner.focus_lost();
    desk.runner.focus_lost();
    assert!(desk.take().contains(&Effect::WindowVisible(false)));
    assert!(desk.runner.poll_interval() > Duration::ZERO);
    desk.runner.poll();
}
