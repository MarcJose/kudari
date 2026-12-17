// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! The app with real shells and a desktop that only writes down what it is asked for. A test
//! binary of its own, as the terminals of a process have one listener.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, reason = "a test")]

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use kudari_core::app::{App, Effect, TerminalCommand};
use kudari_core::driver::{self, Terminals};
use kudari_core::input::{Key, Modifiers, MouseButton};
use kudari_core::pane::{At, Geometry, Pane, Scrolled};
use kudari_core::services::{
    Clipboard, Desktop, Features, GlobalShortcut, Notifications, Screens, Selection, Startup, Themes, Window,
};
use kudari_core::sessions::{SessionType, TerminalId};
use kudari_core::settings::{Settings, Store};
use kudari_core::terminal::{self, Listener, Options, Report};
use kudari_core::view::{self, Effect as Shown, Physical};

/// Settings in memory.
struct Table(RefCell<HashMap<String, String>>);

impl Table {
    fn new(pairs: &[(&str, &str)]) -> Self {
        Self(RefCell::new(
            pairs
                .iter()
                .map(|(key, value)| ((*key).to_string(), (*value).to_string()))
                .collect(),
        ))
    }
}

impl Store for Table {
    fn read(&self, _: &str, key: &str, default: &str) -> String {
        self.0.borrow().get(key).cloned().unwrap_or_else(|| default.to_string())
    }

    fn write(&self, _: &str, key: &str, value: &str) {
        self.0.borrow_mut().insert(key.to_string(), value.to_string());
    }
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

    fn paste(&self, _: Selection) -> String {
        String::new()
    }
}

impl Notifications for Paper {
    fn notify(&self, event: &str, text: &str) -> bool {
        self.add(format!("notify {event} {text}"));
        event != "unknown"
    }
}

impl Desktop for Paper {
    fn open_url(&self, url: &str) {
        self.add(format!("open {url}"));
    }
}

// Everything else is the fallback of the core.
impl Themes for Paper {}
impl Screens for Paper {}
impl Window for Paper {
    fn set_blur(&self, enabled: bool) {
        self.add(format!("blur {enabled}"));
    }

    fn set_color_scheme(&self, scheme: &str) {
        self.add(format!("scheme {scheme}"));
    }

    fn set_tray_visible(&self, visible: bool) {
        self.add(format!("tray {visible}"));
    }
}

impl GlobalShortcut for Paper {}
impl Startup for Paper {}
impl Features for Paper {}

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

/// The line of the screen that shows `line`.
fn line_of(terminal: TerminalId, line: &str) -> usize {
    use alacritty_terminal::grid::Dimensions;
    use alacritty_terminal::index::{Column, Line, Point};
    let backend = terminal::backend(terminal).unwrap();
    let term = backend.lock();
    let last = term.columns() - 1;
    (0..term.screen_lines())
        .find(|&row| {
            let row = Line(row as i32);
            view::text_between(&term, Point::new(row, Column(0)), Point::new(row, Column(last))).trim_end() == line
        })
        .unwrap_or_else(|| panic!("no line {line}"))
}

/// Changes settings and checks what the interface is left to show, beside the settings and
/// the tabs that it always shows anew.
fn settings_change(front: &mut FrontEnd, store: &Table, pairs: &[(&str, &str)], expected: &[Effect]) {
    for (key, value) in pairs {
        store.write("", key, value);
    }
    let (_, effects) = driver::reload_settings(&mut front.app, store, &PAPER);
    let mut expected = expected.to_vec();
    expected.extend([Effect::PublishSettings, Effect::Publish]);
    assert_eq!(effects, expected, "{pairs:?}");
}

// One test, as the terminals of a process have one listener.
#[test]
fn the_app_runs_shells_on_a_desktop_that_only_writes_down() {
    let (sender, events) = channel();
    terminal::set_listener(Box::leak(Box::new(Post(Mutex::new(sender)))));
    let command = if cfg!(windows) { "cmd.exe" } else { "/bin/sh" };
    let store = Table::new(&[("Command", command), ("BadgeEnabled", "true"), ("BadgeText", "box")]);
    let settings = Settings::load(&store);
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

    // At the start, the settings go to the desktop and every terminal shows them.
    PAPER.take();
    assert_eq!(driver::apply_settings(&front.app, &PAPER), [Effect::Repaint(first)]);
    assert_eq!(PAPER.take(), ["scheme system", "blur false"]);
    settings_change(&mut front, &store, &[], &[]);
    let repaint = [Effect::Repaint(first)];
    // The window draws its opacity itself; the terminals stay as they are.
    settings_change(&mut front, &store, &[("Opacity", "80")], &[]);
    assert_eq!(PAPER.take(), ["blur true"]);
    settings_change(&mut front, &store, &[("ShowSystrayIcon", "false")], &[]);
    assert_eq!(PAPER.take(), ["tray false"]);
    settings_change(&mut front, &store, &[("ColorScheme", "dark")], &repaint);
    assert_eq!(PAPER.take(), ["scheme dark"]);
    settings_change(&mut front, &store, &[("FontSize", "14")], &repaint);
    settings_change(&mut front, &store, &[("ScrollBarPosition", "hidden")], &repaint);
    assert!(terminal::scrollbar_space().abs() < f64::EPSILON);
    settings_change(&mut front, &store, &[("Screen", "2")], &[Effect::UpdateWorkArea]);
    assert!(PAPER.take().is_empty());
    // Agents that were allowed for other rights are asked about again.
    let (_, effects) = {
        store.write("", "AllowAgentReading", "true");
        driver::reload_settings(&mut front.app, &store, &PAPER)
    };
    assert_eq!(
        effects,
        [Effect::PublishSettings, Effect::Publish, Effect::AgentAccess(false)]
    );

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
    assert_eq!(front.left, []);
    // A notification the desktop does not show is left for the window.
    let unseen = Effect::Notify {
        event: "unknown",
        text: "Ding".into(),
    };
    front.update(|_| vec![unseen.clone()]);
    assert_eq!(std::mem::take(&mut front.left), [unseen]);
    PAPER.take();
    assert_eq!(front.command(first, TerminalCommand::OpenFolder), []);
    let opened = PAPER.take();
    assert!(opened.len() == 1 && opened[0].starts_with("open "), "{opened:?}");
    assert_eq!(front.command(first, TerminalCommand::WebSearch), []);
    assert!(PAPER.take().is_empty(), "nothing is selected");
    kudari_core::view::select_all(&mut backend.lock());
    assert_eq!(front.command(first, TerminalCommand::WebSearch), []);
    let searched = PAPER.take();
    assert!(
        searched.len() == 1 && searched[0].starts_with("open https://"),
        "{searched:?}"
    );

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

    // The pane: keys, the input method, the mouse and the wheel, in pixels of the interface.
    let geometry = Geometry {
        width: 900.0,
        height: 420.0,
        cell_width: 9.0,
        cell_height: 20.0,
        pixel_ratio: 1.0,
    };
    let at = At {
        terminal: first,
        keyboard: true,
        geometry,
        services: &PAPER,
    };
    let locked = At { keyboard: false, ..at };
    let mut pane = Pane::default();
    let enter = |pane: &mut Pane, at: &At| pane.key(at, Key::Return, Physical::default(), Modifiers::NONE, "\r");
    backend.lock().selection = None;
    // A locked keyboard takes neither text nor keys.
    assert_eq!(pane.commit(&locked, "echo locked"), []);
    assert_eq!(enter(&mut pane, &locked), []);
    assert!(!pane.take_typed());
    assert_eq!(pane.commit(&at, "echo keyed"), [], "the view stays as it is");
    assert!(pane.take_typed());
    enter(&mut pane, &at);
    assert!(pane.take_typed(), "a key types as well");
    front.run_until("the typed command", |_| shows(first, "keyed"));
    assert!(!text(first).contains("locked"));

    // Programs hear of the focus.
    pane.focus(&at, false);
    assert!(!backend.lock().is_focused);
    pane.focus(&at, true);
    assert!(backend.lock().is_focused);

    // The mouse selects in cells of the pixels it is at.
    let (columns, lines) = {
        use alacritty_terminal::grid::Dimensions;
        let term = backend.lock();
        (term.columns(), term.screen_lines())
    };
    let (origin_x, origin_y) = geometry.origin(columns, lines);
    let y = origin_y + (line_of(first, "keyed") as f64 + 0.5) * 20.0;
    let x = |column: f64| origin_x + column * 9.0;
    let left = Some(MouseButton::Left);
    PAPER.take();
    pane.press(&at, (x(0.2), y), left, 1, Modifiers::NONE, Some(true));
    pane.motion(&at, (x(4.8), y), Modifiers::NONE);
    assert_eq!(pane.release(&at, (x(4.8), y), left, Modifiers::NONE, false), []);
    assert!(PAPER.take().is_empty(), "nothing copies without auto copy");
    pane.copy(&at, false);
    assert_eq!(PAPER.take(), ["copy Clipboard keyed"]);
    // A click selects nothing, and a double click a word, which goes into the primary
    // selection.
    pane.press(&at, (x(2.5), y), left, 1, Modifiers::NONE, Some(true));
    pane.release(&at, (x(2.5), y), left, Modifiers::NONE, true);
    assert!(PAPER.take().is_empty(), "a click copies nothing");
    pane.press(&at, (x(2.5), y), left, 2, Modifiers::NONE, Some(true));
    pane.release(&at, (x(2.5), y), left, Modifiers::NONE, true);
    assert_eq!(PAPER.take(), ["copy Primary keyed"]);

    // The wheel scrolls through the history, and typing brings the view back.
    let count = if cfg!(windows) {
        "for /L %i in (1,1,100) do @echo line%i"
    } else {
        "i=1; while [ $i -le 100 ]; do echo line$i; i=$((i+1)); done"
    };
    driver::type_command(&front.app, first, count).unwrap();
    front.run_until("the counted lines", |_| shows(first, "line100"));
    let middle = (450.0, 200.0);
    assert_eq!(pane.wheel(&at, (120, 0), middle, true), [Shown::Scroll(3)]);
    assert_eq!(pane.wheel(&at, (0, 0), middle, true), [], "a turn of nothing");
    assert_eq!(
        pane.scroll(&at, 3),
        Some(Scrolled {
            y: origin_y,
            height: 60.0
        })
    );
    assert_eq!(backend.lock().grid().display_offset(), 3);
    // Down, the lines come in at the bottom.
    assert_eq!(
        pane.scroll(&at, -2),
        Some(Scrolled {
            y: origin_y + (lines - 2) as f64 * 20.0,
            height: 40.0
        })
    );
    assert!(pane.scroll_to(&at, 0.0).is_some());
    assert_eq!(pane.scroll(&at, 1), None, "the top of the history");
    assert_eq!(pane.commit(&at, "echo back"), [Shown::Refresh]);
    assert_eq!(backend.lock().grid().display_offset(), 0);
    assert_eq!(pane.scroll(&at, -1), None, "the end of the history");
    enter(&mut pane, &at);
    front.run_until("the command typed back at the end", |_| shows(first, "back"));
    // A program that asks for the mouse gets the wheel, unless the keyboard is locked: then
    // the view scrolls.
    if cfg!(unix) {
        driver::type_command(&front.app, first, r"printf '\033[?1000h'; echo mo''use").unwrap();
        front.run_until("the mouse for the shell", |_| shows(first, "mouse"));
        assert_eq!(pane.wheel(&locked, (120, 0), middle, true), [Shown::Scroll(3)]);
        assert_eq!(pane.wheel(&at, (120, 0), middle, true), [], "the program got it");
        assert_eq!(backend.lock().grid().display_offset(), 0);
        // The report lands in the line of the shell, which Ctrl+U empties.
        backend.write_user_input(b"\x15".to_vec());
        driver::type_command(&front.app, first, r"printf '\033[?1000l'; echo no''mouse").unwrap();
        front.run_until("the mouse back", |_| shows(first, "nomouse"));
    }
    // Ctrl and the wheel zoom by whole notches.
    assert_eq!(pane.wheel_zoom(&geometry, (60, 0)), 0);
    assert_eq!(pane.wheel_zoom(&geometry, (60, 0)), 1);
    assert_eq!(pane.wheel_zoom(&geometry, (-120, 0)), -1);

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
