// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! The app with real shells and a desktop that only writes down what it is asked for. A test
//! binary of its own, as the terminals of a process have one listener.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, reason = "a test")]

use std::collections::HashMap;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use kudari_core::app::{App, Effect, TerminalCommand};
use kudari_core::driver::{self, Terminals};
use kudari_core::services::{Clipboard, Desktop, GlobalShortcut, Notifications, Screens, Selection, Themes, Window};
use kudari_core::sessions::{SessionType, TerminalId};
use kudari_core::settings::{Settings, Store};
use kudari_core::terminal::{self, Listener, Options, Report};
use kudari_core::theme::Palette;

/// Settings in memory.
struct Table(HashMap<&'static str, String>);

impl Store for Table {
    fn read(&self, _: &str, key: &str, default: &str) -> String {
        self.0.get(key).cloned().unwrap_or_else(|| default.to_string())
    }

    fn write(&self, _: &str, _: &str, _: &str) {}
}

/// Writes down what it is asked for.
struct Paper(Mutex<Vec<String>>);

static PAPER: Paper = Paper(Mutex::new(Vec::new()));

impl Paper {
    fn add(&self, line: String) {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).push(line);
    }

    fn take(&self) -> Vec<String> {
        std::mem::take(&mut *self.0.lock().unwrap_or_else(PoisonError::into_inner))
    }
}

impl Clipboard for Paper {
    fn copy(&self, text: &str, target: Selection) {
        self.add(format!("copy {target:?} {text}"));
    }

    fn copy_rich(&self, _: &str, _: &str) {}

    fn paste(&self, _: Selection) -> String {
        String::new()
    }
}

impl Notifications for Paper {
    fn notify(&self, event: &str, text: &str) {
        self.add(format!("notify {event} {text}"));
    }
}

impl Desktop for Paper {
    fn open_url(&self, url: &str) {
        self.add(format!("open {url}"));
    }

    fn web_search(&self, text: &str) {
        self.add(format!("search {text}"));
    }
}

impl Themes for Paper {
    fn palette(&self, _: Option<&str>) -> Option<Palette> {
        None
    }

    fn installed(&self) -> Vec<(String, String)> {
        Vec::new()
    }
}

impl Screens for Paper {
    fn outputs(&self) -> Vec<String> {
        Vec::new()
    }

    fn pointer_output(&self) -> Option<String> {
        None
    }

    fn active_output(&self) -> String {
        String::new()
    }

    fn work_area(&self, _: &str) -> Option<(i32, i32)> {
        None
    }
}

impl Window for Paper {
    fn slide(&self) {}

    fn set_blur(&self, _: bool) {}

    fn set_color_scheme(&self, _: &str) {}
}

impl GlobalShortcut for Paper {
    fn toggle(&self) -> String {
        String::new()
    }

    fn set_toggle(&self, _: &str) -> bool {
        false
    }

    fn foreign_toggle(&self) -> String {
        String::new()
    }
}

enum Event {
    Report(TerminalId, Report),
    Run(Box<dyn FnOnce() + Send>),
}

struct Post(Mutex<Sender<Event>>);

impl Listener for Post {
    fn run(&self, work: Box<dyn FnOnce() + Send>) {
        let _ = self
            .0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .send(Event::Run(work));
    }

    fn report(&self, terminal: TerminalId, report: Report) {
        let _ = self
            .0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .send(Event::Report(terminal, report));
    }

    fn clipboard(&self) -> &dyn Clipboard {
        &PAPER
    }
}

/// The smallest front end: it keeps what the driver leaves to it.
struct FrontEnd {
    app: App,
    events: Receiver<Event>,
    left: Vec<Effect>,
}

impl FrontEnd {
    fn update(&mut self, action: impl FnOnce(&mut App) -> Vec<Effect>) {
        for effect in action(&mut self.app) {
            if let Some(left) = driver::carry_out(&self.app, effect, &PAPER) {
                if left == Effect::Publish {
                    driver::start_terminals(&mut self.app);
                }
                self.left.push(left);
            }
        }
    }

    fn command(&mut self, terminal: TerminalId, command: TerminalCommand) -> Vec<Effect> {
        self.left.clear();
        self.update(|_| vec![Effect::Terminal { terminal, command }]);
        std::mem::take(&mut self.left)
    }

    /// Takes what the terminals report until `done`.
    fn run_until(&mut self, what: &str, mut done: impl FnMut(&Self) -> bool) {
        let end = Instant::now() + Duration::from_secs(60);
        while !done(self) {
            assert!(Instant::now() < end, "timeout: {what}");
            let Ok(event) = self.events.recv_timeout(Duration::from_millis(50)) else {
                continue;
            };
            match event {
                Event::Run(work) => work(),
                Event::Report(terminal, Report::Output(_)) => self.update(|app| driver::output(app, terminal)),
                Event::Report(terminal, Report::Copied(copied)) => {
                    self.update(|app| driver::copied(app, terminal, copied, true, &PAPER));
                }
                Event::Report(terminal, Report::Exited) => self.update(|app| app.terminal_exited(terminal)),
                Event::Report(_, Report::Bell(_) | Report::Failed) => {}
            }
        }
    }
}

fn text(terminal: TerminalId) -> String {
    terminal::backend(terminal).map_or_else(String::new, |backend| backend.full_text())
}

/// Whether a line of its own has `line`: the command that printed it looks different.
fn shows(terminal: TerminalId, line: &str) -> bool {
    text(terminal).lines().any(|shown| shown.trim_end() == line)
}

// One test, as the terminals of a process have one listener.
#[test]
fn the_app_runs_shells_on_a_desktop_that_only_writes_down() {
    let (sender, events) = channel();
    terminal::set_listener(Box::leak(Box::new(Post(Mutex::new(sender)))));
    let command = if cfg!(windows) { "cmd.exe" } else { "/bin/sh" };
    let settings = Settings::load(&Table(HashMap::from([
        ("Command", command.to_string()),
        ("BadgeEnabled", "true".to_string()),
        ("BadgeText", "box".to_string()),
    ])));
    terminal::apply_options(Options::from_settings(&settings));
    let mut front = FrontEnd {
        app: App::new(settings),
        events,
        left: Vec::new(),
    };
    front.update(App::start);
    front.update(|app| app.set_geometry(900, 420, 9.0, 20.0));
    let first = front.app.active_terminal().expect("a terminal");
    assert!(front.app.model().failed_starts.is_empty());
    assert!(front.left.contains(&Effect::Publish));

    // What scripts type runs, unless the keyboard of the terminal is locked.
    driver::type_command(&front.app, first, "echo one&& echo two").unwrap();
    front.run_until("the output", |_| shows(first, "one") && shows(first, "two"));
    assert_eq!(
        driver::type_command(&front.app, 99, "echo"),
        Err("There is no terminal 99.".to_string())
    );

    // Output starts the silence again.
    let backend = terminal::backend(first).unwrap();
    *backend.last_output.lock().unwrap() = Instant::now().checked_sub(Duration::from_secs(100)).unwrap();
    front.update(|_| vec![Effect::RestartSilence(first)]);
    assert!(backend.last_output.lock().unwrap().elapsed() < Duration::from_secs(50));
    *backend.last_output.lock().unwrap() = Instant::now().checked_sub(Duration::from_secs(100)).unwrap();
    front.update(|app| driver::output(app, first));
    assert!(backend.last_output.lock().unwrap().elapsed() < Duration::from_secs(50));

    // A poll gives the tab its title, and paints a terminal whose badge changed anew.
    front.left.clear();
    front.update(driver::poll);
    assert!(!front.app.model().tabs[0].title.is_empty());
    assert!(front.left.contains(&Effect::Repaint(first)), "{:?}", front.left);
    front.left.clear();
    front.update(driver::poll);
    assert!(!front.left.contains(&Effect::Repaint(first)), "the badge is the same");

    // What the desktop can do goes there, and nothing of it is left to show.
    PAPER.take();
    front.left.clear();
    front.update(|_| {
        vec![Effect::Notify {
            event: "bell",
            text: "Ding".into(),
        }]
    });
    assert_eq!(PAPER.take(), ["notify bell Ding"]);
    assert_eq!(front.command(first, TerminalCommand::OpenFolder), []);
    let opened = PAPER.take();
    assert!(opened.len() == 1 && opened[0].starts_with("open "), "{opened:?}");
    assert_eq!(front.command(first, TerminalCommand::WebSearch), []);
    assert!(PAPER.take().is_empty(), "nothing is selected");

    // Programs copy with OSC 52; the shell of Windows has no command to print it.
    if cfg!(unix) {
        driver::type_command(&front.app, first, r"printf '\033]52;c;aGk=\007'; echo do''ne").unwrap();
        front.run_until("the copied text", |_| {
            shows(first, "done") && !PAPER.0.lock().unwrap().is_empty()
        });
        assert_eq!(PAPER.take(), ["copy Clipboard hi"]);
    }

    // What takes a dialog is left to the front end.
    for command in [
        TerminalCommand::AdjustHistory,
        TerminalCommand::SaveOutput,
        TerminalCommand::Print,
        TerminalCommand::AutoSave(true),
    ] {
        let left = front.command(first, command.clone());
        assert_eq!(
            left,
            [Effect::Terminal {
                terminal: first,
                command
            }]
        );
    }

    // The output goes to a file until the user stops it.
    assert!(!driver::auto_saves(&front.app));
    let file = std::env::temp_dir().join(format!("kudari-driver-{}.txt", std::process::id()));
    *backend.auto_save.lock().unwrap() = Some(file.clone());
    assert!(driver::auto_saves(&front.app));
    front.update(|_| vec![Effect::AutoSave]);
    front.run_until("the saved output", |_| {
        std::fs::read_to_string(&file).is_ok_and(|saved| saved.contains("two"))
    });
    assert_eq!(front.command(first, TerminalCommand::AutoSave(false)), []);
    assert!(!driver::auto_saves(&front.app));
    let _ = std::fs::remove_file(&file);

    // Programs see the mouse as the user says.
    assert_eq!(front.command(first, TerminalCommand::MouseTracking(false)), []);
    assert!(!backend.tracks_mouse());
    assert_eq!(front.command(first, TerminalCommand::MouseTracking(true)), []);
    assert!(backend.tracks_mouse());

    // A cleared terminal has to be painted anew.
    let reset = front.command(first, TerminalCommand::Reset);
    assert_eq!(reset, [Effect::Repaint(first)]);
    assert!(!text(first).contains("two"));
    assert_eq!(front.command(first, TerminalCommand::Paste("echo pasted\r".into())), []);
    front.run_until("the pasted command", |_| shows(first, "pasted"));

    // A second shell, which ends by itself and takes its tab with it.
    let host = Terminals { has_focus: true };
    front.update(|app| app.add_session(SessionType::Single, &host).1);
    let second = front.app.active_terminal().unwrap();
    assert_ne!(second, first);
    assert!(terminal::backend(second).is_some());
    driver::type_command(&front.app, second, "exit").unwrap();
    front.run_until("the end of the second shell", |_| terminal::backend(second).is_none());
    assert_eq!(front.app.model().tabs.len(), 1);

    // Nobody runs in a terminal that is gone.
    assert_eq!(front.command(second, TerminalCommand::Reset), []);
    front.update(|_| vec![Effect::Stop(first)]);
    assert!(terminal::backend(first).is_none());
}
