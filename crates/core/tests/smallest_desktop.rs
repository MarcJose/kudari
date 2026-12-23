// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! An interface with only what is a must, in which Kudari has to work: the template for one on
//! another desktop, and what every desktop gets that offers nothing more. A real shell runs in
//! it, and `smallest` has what it brings. A test binary of its own, as the terminals of a process
//! have one listener.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    reason = "a test"
)]

mod smallest;

use std::sync::mpsc::{Receiver, channel};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use kudari_core::agent::{Asker, Error, Request};
use kudari_core::app::{App, Effect};
use kudari_core::canvas::Glyphs;
use kudari_core::colors;
use kudari_core::dialogs::{Dialog, Dialogs, Welcome};
use kudari_core::fonts::Fonts;
use kudari_core::frames::Look;
use kudari_core::input::{Key, Modifiers};
use kudari_core::menus::States;
use kudari_core::pane::{At, Geometry, Pane};
use kudari_core::quads::{Layer, Quads};
use kudari_core::runner::{Event, Runner, listen};
use kudari_core::screen::{Screen, Shown};
use kudari_core::services::{Clipboard, Selection};
use kudari_core::sessions::TerminalId;
use kudari_core::settings::Store;
use kudari_core::shells;
use kudari_core::terminal::{self, Report};
use kudari_core::view::Physical;

use serde_json::Value;
use smallest::{BOARD, Blocks, Smallest};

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
            cursor_fade: 1.0,
            hints: false,
            opaque: true,
            most: 4096,
        };
        self.screen.forget();
        let drawn = self
            .screen
            .draw(|| backend.lock(), &mut self.pane, &mut self.glyphs, &shown);
        assert!(drawn.ready);
        let quads: &mut Quads = self.screen.sheet();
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
    // Nor what a toolkit brings later.
    desk.runner.paste_text(terminal, "locked".into());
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
    entries_do_what_they_say(&mut desk);
    dialogs_come_one_after_the_other(&mut desk);
    the_welcome_asks_once(&mut desk);
    yakuake_leaves_its_settings(&mut desk);
    an_agent_waits_for_the_user(&mut desk);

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

/// The entry of a menu with this value under `key`, wherever it is.
fn entry(menu: &Value, key: &str, value: &str) -> Value {
    fn find(menu: &Value, key: &str, value: &str) -> Option<Value> {
        menu.as_array()?.iter().find_map(|entry| {
            let is = entry.get(key).and_then(Value::as_str) == Some(value);
            is.then(|| entry.clone())
                .or_else(|| find(entry.get("entries")?, key, value))
        })
    }
    find(menu, key, value).unwrap_or_else(|| panic!("no {value} in {menu}"))
}

/// Every kind of entry of the menus, and that of a tab for its own one, not for the one in front.
fn entries_do_what_they_say(desk: &mut Desk) {
    let menu = desk.runner.main_menu();
    assert_eq!(
        desk.runner.pick(&entry(&menu, "name", "help_about_app"), None),
        Some(Dialog::About)
    );
    let keeps = desk.runner.settings().keep_open;
    assert_eq!(desk.runner.pick(&entry(&menu, "name", "keep-open"), None), None);
    assert_eq!(desk.runner.settings().keep_open, !keeps);
    let menu = desk.runner.main_menu();
    desk.runner.pick(&entry(&menu, "name", "keep-open"), None);
    assert_eq!(desk.runner.settings().keep_open, keeps, "a checked one is switched off");
    desk.runner.pick(&entry(&menu, "text", "60%"), None);
    assert_eq!(desk.runner.settings().width, 60);

    let link = serde_json::json!({"type": "link", "link": "https://example.org", "copy": true});
    desk.runner.pick(&link, None);
    assert_eq!(BOARD.paste(Selection::Clipboard), "https://example.org");

    let first = desk.runner.model().tabs[0].id;
    let menu = desk.runner.session_menu();
    desk.runner.pick(&entry(&menu, "name", "new-session"), None);
    let tabs = desk.runner.model().tabs;
    assert_eq!((tabs.len(), tabs[1].selected), (2, true));
    let second = tabs[1].id;

    // The first tab is behind the second one, and its menu is about itself.
    let menu = desk.runner.tab_menu(first);
    desk.runner
        .pick(&entry(&menu, "name", "toggle-session-prevent-closing"), Some(first));
    let closable: Vec<_> = desk.runner.model().tabs.iter().map(|tab| tab.closable).collect();
    assert_eq!(closable, [false, true]);
    let checked = |desk: &mut Desk, tab| {
        entry(&desk.runner.tab_menu(tab), "name", "toggle-session-prevent-closing")["checked"] == true
    };
    assert!(checked(desk, first) && !checked(desk, second));
    desk.runner.trigger_for(first, "toggle-session-prevent-closing", false);
    assert!(!checked(desk, first));

    let color = entry(&desk.runner.tab_menu(first), "type", "tab-color");
    assert_eq!(
        desk.runner.pick(&color, Some(first)),
        Some(Dialog::TabColor(first, String::new()))
    );
    let mut dialogs = Dialogs::default();
    dialogs.open(&mut desk.runner, Dialog::TabColor(first, "#102030".into()));
    dialogs.answer(&mut desk.runner, true);
    assert_eq!(desk.runner.model().tabs[0].color, "#102030");
    let menu = desk.runner.tab_menu(first);
    desk.runner.pick(&entry(&menu, "text", "Reset Tab Color"), Some(first));
    assert_eq!(desk.runner.model().tabs[0].color, "");

    desk.runner.pick(&entry(&menu, "name", "close-session"), Some(second));
    assert_eq!(desk.runner.model().tabs.len(), 1);
}

/// The window stays open until the last dialog has its answer, and only what the user accepts
/// happens.
fn dialogs_come_one_after_the_other(desk: &mut Desk) {
    let tab = desk.runner.model().tabs[0].id;
    let terminal = desk.terminal;
    let mut dialogs = Dialogs::default();
    let rename = Dialog::rename(&mut desk.runner, tab);
    assert_eq!(rename, Dialog::Rename(tab, desk.runner.model().tabs[0].title.clone()));
    assert_eq!(rename.title(), "Rename Session");
    dialogs.open(&mut desk.runner, rename);
    let lines = terminal::backend(terminal).unwrap().history_lines();
    let history = Dialog::history(terminal);
    assert_eq!(history, Dialog::History(terminal, i32::try_from(lines).unwrap()));
    dialogs.open(&mut desk.runner, history);

    desk.runner.front().focus.set(false);
    desk.runner.focus_lost();
    if let Some(Dialog::Rename(_, title)) = dialogs.front_mut() {
        *title = " logs ".into();
    }
    dialogs.answer(&mut desk.runner, true);
    assert_eq!(desk.runner.model().tabs[0].title, "logs");
    // The first one can be the dialog that closed.
    desk.runner.focus_lost();
    desk.runner.focus_lost();
    assert!(desk.runner.app().window_visible(), "the next dialog has the focus");

    if let Some(Dialog::History(_, lines)) = dialogs.front_mut() {
        *lines = 7;
    }
    dialogs.answer(&mut desk.runner, false);
    assert_eq!(terminal::backend(terminal).unwrap().history_lines(), lines);
    assert_eq!(dialogs.front(), None);
    let color = desk.runner.model().tabs[0].color.clone();
    for dialog in [
        Dialog::Rename(tab, "other".into()),
        Dialog::TabColor(tab, "#123456".into()),
    ] {
        dialogs.open(&mut desk.runner, dialog);
        dialogs.answer(&mut desk.runner, false);
    }
    let tabs = desk.runner.model().tabs;
    assert_eq!((tabs[0].title.as_str(), &tabs[0].color), ("logs", &color), "cancelled");
    dialogs.open(&mut desk.runner, Dialog::History(terminal, 500));
    dialogs.answer(&mut desk.runner, true);
    assert_eq!(terminal::backend(terminal).unwrap().history_lines(), 500);
    assert!(Dialog::memory(terminal, 500).starts_with("About "));
    assert_eq!(Dialog::About.accept(), None);
    dialogs.answer(&mut desk.runner, true);
    desk.runner.front().focus.set(true);
}

/// The first start asks for the shortcut and the start with the session, each where the desktop has
/// it, and only once.
fn the_welcome_asks_once(desk: &mut Desk) {
    let welcome = |desk: &Desk| Welcome::new(desk.runner.front());
    let first = |desk: &Desk| desk.runner.front().store.0.borrow().get("FirstRun").cloned();
    let mut dialogs = Dialogs::default();
    let bare = welcome(desk);
    assert_eq!((&bare.shortcut, bare.autostart), (&None, None));
    assert!(!bare.hints.is_empty(), "the user hears what is missing");
    let bare = Dialog::Welcome(bare);
    assert!(bare.text().contains("“kudari”") && !bare.text().contains("pick another one"));

    desk.runner.front().toggle.replace(Some(String::new()));
    desk.runner.front().autostart.set(Some(false));
    let mut asked = welcome(desk);
    assert_eq!((asked.shortcut.as_deref(), asked.autostart), (Some("F12"), Some(true)));
    asked.recorded("F5".into());
    assert_eq!(asked.shortcut.as_deref(), Some("F12"), "nobody asked for keys");
    for (keys, shortcut) in [("Esc", "F12"), ("F11", "F11")] {
        asked.records = true;
        asked.recorded(keys.into());
        assert_eq!((asked.shortcut.as_deref(), asked.records), (Some(shortcut), false));
    }
    dialogs.open(&mut desk.runner, Dialog::Welcome(asked));
    dialogs.answer(&mut desk.runner, true);
    let Some(Dialog::Welcome(again)) = dialogs.front_mut() else {
        panic!("another program has F11")
    };
    assert!(
        again
            .refused
            .as_deref()
            .is_some_and(|why| why.contains("Another program"))
    );
    assert_eq!(
        desk.runner.front().autostart.get(),
        Some(false),
        "not before all is right"
    );
    again.records = true;
    again.recorded("F12".into());
    assert_eq!(again.refused, None);
    dialogs.answer(&mut desk.runner, true);
    assert_eq!(dialogs.front(), None);
    assert_eq!(desk.runner.front().toggle.borrow().as_deref(), Some("F12"));
    assert_eq!(desk.runner.front().autostart.get(), Some(true));
    assert_eq!(first(desk).as_deref(), Some("false"));

    desk.runner.front().autostart.set(Some(false));
    let mut without = welcome(desk);
    without.autostart = Some(false);
    dialogs.open(&mut desk.runner, Dialog::Welcome(without));
    dialogs.answer(&mut desk.runner, true);
    assert_eq!(desk.runner.front().autostart.get(), Some(false));

    // Who cancels gets neither, and no question at the next start.
    desk.runner.front().store.0.borrow_mut().remove("FirstRun");
    desk.runner.front().toggle.replace(Some(String::new()));
    desk.runner.front().autostart.set(Some(false));
    let asked = welcome(desk);
    dialogs.open(&mut desk.runner, Dialog::Welcome(asked));
    dialogs.answer(&mut desk.runner, false);
    let front = desk.runner.front();
    assert_eq!(
        (front.toggle.take().as_deref(), front.autostart.take()),
        (Some(""), Some(false))
    );
    assert_eq!(first(desk).as_deref(), Some("false"));
}

/// Yakuake's settings come over if the user wants them: at the first start, or later from the settings.
fn yakuake_leaves_its_settings(desk: &mut Desk) {
    let width = |desk: &Desk| desk.runner.settings().width;
    let (mut dialogs, before) = (Dialogs::default(), width(desk));
    assert_eq!(Welcome::new(desk.runner.front()).import, None, "there is no Yakuake");
    desk.runner.import();
    assert_eq!(width(desk), before);

    let front = desk.runner.front();
    front.yakuake.set(Some(61));
    front.toggle.replace(Some(String::new()));
    front.foreign.replace("F11".into());
    let mut asked = Welcome::new(front);
    assert_eq!((asked.shortcut.as_deref(), asked.import), (Some("F11"), Some(true)));
    front.toggle.replace(Some("F12".into()));
    assert_eq!(
        Welcome::new(front).shortcut.as_deref(),
        Some("F12"),
        "its own comes first"
    );
    asked.shortcut = Some("F12".into());
    for (import, accepted, then) in [(false, true, before), (true, false, before), (true, true, 61)] {
        asked.import = Some(import);
        dialogs.open(&mut desk.runner, Dialog::Welcome(asked.clone()));
        dialogs.answer(&mut desk.runner, accepted);
        assert_eq!(width(desk), then, "{import} {accepted}");
    }

    desk.runner.front().yakuake.set(Some(62));
    desk.runner.update(App::ask_import);
    let shown = desk.runner.front().shown.take();
    let question = shown.into_iter().find_map(|effect| match effect {
        Effect::Ask(question) => Some(question),
        _ => None,
    });
    let question = question.unwrap();
    assert_eq!(Dialog::import().text(), Dialog::Question(question.clone()).text());
    dialogs.open(&mut desk.runner, Dialog::Question(question));
    dialogs.answer(&mut desk.runner, true);
    assert_eq!(width(desk), 62);
    let front = desk.runner.front();
    front.toggle.take();
    front.yakuake.take();
}

/// An agent gets nothing before the user allowed it, and no key does that by accident. Where it goes
/// first, so does the question.
fn an_agent_waits_for_the_user(desk: &mut Desk) {
    let mut dialogs = Dialogs::default();
    let asker = || Asker {
        name: Some("<b>odd</b>"),
        ..Asker::default()
    };
    let shown = |desk: &Desk, effect: &Effect| desk.runner.front().shown.borrow().contains(effect);
    let list = |desk: &mut Desk, agent: &str| desk.runner.agent_request(Some(agent), Request::Terminals);
    assert!(
        matches!(list(desk, "one"), Err(Error::Denied(_))),
        "the settings do not allow it"
    );
    desk.runner.set_setting("AllowAgentReading", "true");
    assert_eq!(list(desk, "one"), Err(Error::Waiting));
    assert!(shown(desk, &Effect::AskAgent("one".into())));
    assert_eq!(
        Dialog::agent(&desk.runner, "two", asker()),
        None,
        "nobody asks about it"
    );
    let question = Dialog::agent(&desk.runner, "one", asker()).unwrap();
    assert!(!question.takes_return() && Dialog::About.takes_return());
    let text = question.text();
    assert!(text.contains("calls itself <b>odd</b>.\n\nAllow this only"), "{text}");
    assert!(!text.contains("<p>") && !text.contains("html"), "{text}");
    dialogs.open(&mut desk.runner, question);
    dialogs.answer(&mut desk.runner, true);
    assert!(shown(desk, &Effect::AgentAccess(true)));
    assert!(list(desk, "one").unwrap().contains("sessions"));

    assert_eq!(list(desk, "two"), Err(Error::Waiting));
    let question = Dialog::agent(&desk.runner, "two", asker()).unwrap();
    dialogs.open(&mut desk.runner, Dialog::About);
    dialogs.open(&mut desk.runner, question);
    desk.runner.front().shown.borrow_mut().clear();
    desk.runner.update(|app| app.agent_gone("two"));
    assert!(shown(desk, &Effect::CloseAgentQuestion));
    dialogs.withdraw_agent(&mut desk.runner);
    assert_eq!(dialogs.front(), Some(&Dialog::About));
    dialogs.answer(&mut desk.runner, false);
    assert_eq!(dialogs.front(), None);
    assert_eq!(list(desk, "three"), Err(Error::Waiting));
    let question = Dialog::agent(&desk.runner, "three", asker()).unwrap();
    dialogs.open(&mut desk.runner, question);
    dialogs.answer(&mut desk.runner, false);
    assert!(matches!(list(desk, "three"), Err(Error::Denied(_))));
    desk.runner.set_setting("AllowAgentReading", "false");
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
        // A program without brackets in a shell that has them. The shell switches them off before it
        // sets the terminal back, which would lose the end of a line that comes in between.
        desk.type_text("echo rea''dy; while read -r line; do eval \"$line\"; done\r");
        desk.until("a program without brackets", |desk| {
            !terminal::backend(terminal).unwrap().bracketed_paste()
                && desk.text().lines().any(|line| line.trim() == "ready")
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
        // A toolkit that gives the clipboard only later is asked for it.
        desk.runner.front().late.set(true);
        desk.runner.paste(terminal, Selection::Primary);
        assert_eq!(desk.runner.front().asked.take(), [(terminal, Selection::Primary)]);
        desk.runner.front().late.set(false);
        desk.runner.paste_text(terminal, "echo la''ter".into());
        desk.type_text("\r");
        desk.until("the text that came later", |desk| {
            desk.text().lines().any(|line| line.trim() == "later")
        });
        terminal::backend(terminal).unwrap().write_user_input(vec![4]);
    }
    // The first loss of the focus still belongs to the question.
    desk.runner.front().focus.set(false);
    desk.runner.focus_lost();
    desk.runner.focus_lost();
    assert!(!desk.runner.app().window_visible());
    let show = |desk: &mut Desk| {
        desk.runner.front().focus.set(true);
        desk.runner.toggle_window();
        desk.runner.after_show();
    };
    show(desk);

    // A dialog within the window never had the focus of its own.
    desk.runner.set_dialog(true);
    desk.runner.set_dialog(false);
    desk.runner.focus_is_back();
    desk.runner.front().focus.set(false);
    desk.runner.focus_lost();
    assert!(!desk.runner.app().window_visible());
    show(desk);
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

    // On Linux and macOS as well.
    let bash = shells::installed().iter().find(|shell| shell.id == "bash");
    if let Some(shell) = bash.filter(|_| cfg!(unix)) {
        let menu = desk.runner.session_menu();
        desk.runner.pick(&entry(&menu, "shell", &shell.id), None);
        let third = desk.runner.model().layout.unwrap().1;
        let bash = terminal::backend(third).unwrap();
        bash.write_user_input(b"echo it is ${BASH_VERSION:+bash}\r".to_vec());
        desk.until("bash", |_| bash.full_text().contains("it is bash"));
        desk.runner.update(|app| app.close_terminal(third));
    }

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
