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

use alacritty_terminal::grid::Dimensions;
use kudari_core::app::{App, Effect, TerminalCommand};
use kudari_core::driver::{self, Terminals};
use kudari_core::input::{Key, Modifiers, MouseButton};
use kudari_core::pane::{At, Geometry, Pane, Scrolled, Search, Underline};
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
                Event::Report(terminal, Report::Exited) => self.update(|app| driver::exited(app, terminal)),
                Event::Report(_, Report::Bell(_) | Report::Failed | Report::Missed(_)) => {}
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

/// Takes output until the screen stays the same for a moment: a shell draws its prompt after
/// the output, and on a full screen the lines move up for it.
fn settle(front: &mut FrontEnd, terminal: TerminalId) {
    let mut last = (String::new(), Instant::now());
    front.run_until("a still screen", |_| {
        let now = text(terminal);
        if now == last.0 {
            last.1.elapsed() > Duration::from_millis(300)
        } else {
            last = (now, Instant::now());
            false
        }
    });
}

/// The line of the screen that shows `line`.
fn line_of(terminal: TerminalId, line: &str) -> usize {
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

/// A shell that fails before anyone used it stays with the reason, and starts again when the user
/// asks. One that a user worked with closes, whatever its exit code.
fn a_shell_that_fails_at_once_stays(front: &mut FrontEnd, settings: &Settings, first: TerminalId) {
    let command = if cfg!(windows) {
        "cmd.exe /c echo no such distribution& exit 3"
    } else {
        "/bin/sh -c 'echo no such distribution; exit 3'"
    };
    let broken = Options {
        command: command.to_string(),
        ..Options::from_settings(settings)
    };
    terminal::apply_options(broken);
    let host = Terminals { has_focus: true };
    front.update(|app| app.add_session(SessionType::Single, &host).1);
    let failed = front.app.active_terminal().unwrap();
    assert_ne!(failed, first);
    front.run_until("the end of the broken shell", |_| terminal::backend(failed).is_none());
    let model = front.app.model();
    assert_eq!(model.tabs.len(), 2);
    let expected = "no such distribution\n\nThe program ended with exit code 3.";
    assert_eq!(model.failed_starts, [(failed, expected.to_string())]);

    terminal::apply_options(Options::from_settings(settings));
    front.update(|app| app.retry_start(failed));
    assert!(front.app.model().failed_starts.is_empty());
    front.run_until("a prompt", |_| !text(failed).trim().is_empty());
    settle(front, failed);
    driver::type_command(&front.app, failed, "exit 3").unwrap();
    front.run_until("the end of the shell", |_| terminal::backend(failed).is_none());
    assert_eq!(front.app.model().tabs.len(), 1);
}

/// The shell that starts without a command in the settings is idle at its prompt, so its tab closes
/// at once; on macOS, `login` starts that shell. With a program in it, Kudari asks.
fn a_tab_closes_without_a_question_at_the_prompt(front: &mut FrontEnd, settings: &Settings) {
    // Without a file of its own, zsh asks a new user what to do instead of showing a prompt.
    let folder = std::env::temp_dir().join(format!("kudari-login-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join(".zshrc"), "").unwrap();
    let login = Options {
        command: String::new(),
        environment: format!("ZDOTDIR={}", folder.display()),
        ..Options::from_settings(settings)
    };
    let host = Terminals { has_focus: true };
    let (program, seconds) = if cfg!(windows) {
        ("ping", "ping -n 60 127.0.0.1")
    } else {
        ("sleep", "sleep 60")
    };
    for busy in [false, true] {
        terminal::apply_options(login.clone());
        front.update(|app| app.add_session(SessionType::Single, &host).1);
        terminal::apply_options(Options::from_settings(settings));
        let terminal = front.app.active_terminal().unwrap();
        let session = front.app.stack().active_id().unwrap();
        front.run_until("a prompt", |_| !text(terminal).trim().is_empty());
        settle(front, terminal);
        // Only a shell that ran a command is at its prompt for sure.
        driver::type_command(&front.app, terminal, "echo at\"\"prompt").unwrap();
        front.run_until("the first command", |_| text(terminal).contains("atprompt"));
        settle(front, terminal);
        if busy {
            driver::type_command(&front.app, terminal, seconds).unwrap();
            let name = || terminal::backend(terminal)?.process_name();
            front.run_until("the program", |_| {
                name().is_some_and(|name| name.eq_ignore_ascii_case(program))
            });
        }
        front.left.clear();
        front.update(|app| app.close_session(session, &host));
        let asked = front.left.iter().find_map(|effect| match effect {
            Effect::Ask(question) => Some(question.clone()),
            _ => None,
        });
        assert_eq!(asked.is_some(), busy, "{:?}", text(terminal));
        if let Some(question) = asked {
            assert!(question.text.to_lowercase().contains(program), "{}", question.text);
            front.update(|app| app.answer(question.id, true));
        }
        assert!(front.app.stack().session(session).is_none());
    }
    std::fs::remove_dir_all(&folder).unwrap();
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

    // What a history takes goes by the width of the active terminal and how many are open.
    let columns = terminal::backend(first).expect("the first terminal").size().0;
    let memory = driver::history_memory(&front.app, 1000);
    assert_eq!(memory.each, terminal::history_bytes(1000, columns));
    assert_eq!((memory.all, memory.warn), (memory.each, false));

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
    assert!(pane.selection_contains(&at, (x(2.5), y)));
    assert!(!pane.selection_contains(&at, (x(20.5), y)));
    assert_eq!(pane.selection_text(&at).as_deref(), Some("keyed"));

    // The wheel scrolls through the history, and typing brings the view back.
    let count = if cfg!(windows) {
        "for /L %i in (1,1,100) do @echo line%i"
    } else {
        "i=1; while [ $i -le 100 ]; do echo line$i; i=$((i+1)); done"
    };
    driver::type_command(&front.app, first, count).unwrap();
    // With the prompt after them: if it came later, it would move the view while it is scrolled.
    front.run_until("the counted lines and the prompt", |_| {
        shows(first, "line100") && !text(first).trim_end().ends_with("line100")
    });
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

    // Search: backwards from the cursor, while typing, and with all matches for the scrollbar.
    assert!(pane.find(&at, "line42", true, Search::default()));
    assert_eq!(pane.selection_text(&at).as_deref(), Some("line42"));
    assert!(!pane.find(&at, "zzz-not-there", true, Search::default()));
    assert_eq!(pane.find_near(&at, "line9", Search::default()), Some(true));
    let expression = Search {
        regular_expression: true,
        ..Search::default()
    };
    assert_eq!(pane.find_near(&at, "x*", expression), Some(false), "matches nothing");
    assert_eq!(
        pane.find_near(&at, "zzz-not-there", Search::default()),
        None,
        "not near"
    );
    let all = Search {
        highlight_all: true,
        ..Search::default()
    };
    assert!(pane.find(&at, "line1", true, all));
    assert!(pane.search_lines(&at, 100).is_some_and(|lines| !lines.is_empty()));
    pane.clear_search();
    assert_eq!(pane.search_lines(&at, 100), None);
    assert!(pane.has_selection(&at), "the match stays selected");
    pane.end_search(&at);
    assert!(!pane.has_selection(&at));
    pane.select_all(&at);
    assert!(pane.has_selection(&at));
    pane.clear_selection(&at);
    assert!(!pane.has_selection(&at));
    pane.select_line(&at);
    assert!(pane.has_selection(&at));
    pane.clear_selection(&at);
    // The lines above the screen go.
    assert!(backend.lock().grid().history_size() > 0);
    pane.clear_scrollback(&at);
    assert_eq!(backend.lock().grid().history_size(), 0);

    // Links: found under the pointer, underlined, and opened with Ctrl and a click.
    driver::type_command(&front.app, first, "echo https://example.org/x").unwrap();
    front.run_until("the link", |_| shows(first, "https://example.org/x"));
    settle(&mut front, first);
    let row = line_of(first, "https://example.org/x");
    let on_link = (x(3.5), origin_y + (row as f64 + 0.5) * 20.0);
    let link = pane.link(&at, on_link, false).expect("a link");
    assert_eq!(link.target, "https://example.org/x");
    assert_eq!(
        pane.underline(&at, on_link, false),
        Some(Underline {
            x: origin_x,
            y: origin_y + (row as f64 + 1.0) * 20.0 - 1.0,
            width: 21.0 * 9.0
        })
    );
    assert!(pane.link(&at, (x(30.5), on_link.1), false).is_none(), "beside it");
    PAPER.take();
    pane.press(&at, on_link, left, 1, Modifiers::CONTROL, Some(true));
    pane.release(&at, on_link, left, Modifiers::CONTROL, false);
    assert_eq!(PAPER.take(), ["open https://example.org/x"]);
    // The pointer is over something new in another cell, or with Ctrl.
    assert!(pane.hover_changed(&at, on_link, false));
    assert!(!pane.hover_changed(&at, on_link, false));
    assert!(pane.hover_changed(&at, on_link, true));
    assert!(pane.hover_changed(&at, (x(4.5), on_link.1), true));
    pane.forget_hover();
    assert!(pane.hover_changed(&at, (x(4.5), on_link.1), true));
    // A word that names a color.
    driver::type_command(&front.app, first, "echo tomato").unwrap();
    front.run_until("the color", |_| shows(first, "tomato"));
    settle(&mut front, first);
    let tomato = (x(1.5), origin_y + (line_of(first, "tomato") as f64 + 0.5) * 20.0);
    assert_eq!(pane.color_word(&at, tomato).as_deref(), Some("tomato"));

    // Link numbers: the web addresses at once, files from a thread, only while they show.
    let folder = std::env::temp_dir();
    let name = format!("kudari-pane-{}.txt", std::process::id());
    std::fs::write(folder.join(&name), "").unwrap();
    let go = if cfg!(windows) { "cd /d" } else { "cd" };
    driver::type_command(
        &front.app,
        first,
        &format!("{go} \"{}\"&& echo {name}", folder.display()),
    )
    .unwrap();
    front.run_until("the file name", |_| shows(first, &name));
    settle(&mut front, first);
    let words = pane.hints(&backend.lock(), true).expect("new words");
    assert!(pane.hints(&backend.lock(), true).is_none(), "the same words");
    let targets =
        |pane: &Pane| -> Vec<String> { pane.view().hints().iter().map(|(target, ..)| target.clone()).collect() };
    assert!(targets(&pane).contains(&link.target), "{:?}", targets(&pane));
    assert!(!targets(&pane).iter().any(|target| target.ends_with(&name)));
    let (found, files) = channel();
    pane.look_for_hint_files(&at, words.clone(), move |hint_files| found.send(hint_files).unwrap());
    let hint_files = files.recv_timeout(Duration::from_secs(10)).unwrap();
    pane.hint_files(hint_files);
    // Windows knows the folder of a shell only from its marks, which cmd.exe does not send.
    if cfg!(unix) {
        assert!(
            targets(&pane).iter().any(|target| target.ends_with(&name)),
            "{:?}",
            targets(&pane)
        );
    }
    // Files found after the numbers went away stay away.
    assert!(pane.hints(&backend.lock(), false).is_none());
    assert!(targets(&pane).is_empty());
    let (found, files) = channel();
    pane.look_for_hint_files(&at, words, move |hint_files| found.send(hint_files).unwrap());
    pane.hint_files(files.recv_timeout(Duration::from_secs(10)).unwrap());
    assert!(targets(&pane).is_empty());
    let _ = std::fs::remove_file(folder.join(&name));

    // Screen readers: the text of the screen, made anew only when it changed, and the output
    // since they were told last.
    assert_eq!(pane.new_output(&at, true), None, "notes only where the cursor is");
    let made = pane.read_screen(&at, |_, screen, made| (screen.text().contains("tomato"), made));
    assert!(made.is_some_and(|(shown, _)| shown));
    assert_eq!(
        made,
        pane.read_screen(&at, |_, screen, made| (screen.text().contains("tomato"), made))
    );
    driver::type_command(&front.app, first, "echo reader").unwrap();
    front.run_until("the output for the reader", |_| shows(first, "reader"));
    settle(&mut front, first);
    assert!(pane.new_output(&at, false).is_some_and(|text| text.contains("reader")));
    // A restart, as when a screen reader comes, starts from where the cursor is now.
    driver::type_command(&front.app, first, "echo again").unwrap();
    front.run_until("more output", |_| shows(first, "again"));
    settle(&mut front, first);
    assert_eq!(pane.new_output(&at, true), None);
    assert_ne!(made.map(|(_, made)| made), pane.read_screen(&at, |_, _, made| made));
    assert!(pane.reader_cursor(&at).is_some());
    let corner = (origin_x + 4.5, origin_y + 10.0);
    assert_eq!(pane.reader_offset_at(&at, corner), Some(0));
    assert_eq!(pane.reader_character(&at, 0), Some((origin_x, origin_y)));
    assert_eq!(pane.reader_offset_at(&at, (origin_x - 5.0, origin_y - 5.0)), None);
    pane.select_line(&at);
    assert!(pane.reader_selection(&at).is_some());
    pane.clear_selection(&at);
    // What the user typed is no news: the pane notes it, and the screen reader takes it.
    assert_eq!(pane.commit(&at, " "), []);
    let _ = pane.new_output(&at, false);
    assert!(!pane.take_typed(), "the screen reader took it");

    // A second shell, which ends by itself and takes its tab with it.
    let host = Terminals { has_focus: true };
    front.update(|app| app.add_session(SessionType::Single, &host).1);
    let second = front.app.active_terminal().unwrap();
    assert_ne!(second, first);
    assert!(terminal::backend(second).is_some());
    let memory = driver::history_memory(&front.app, 1000);
    assert_eq!(memory.all, 2 * memory.each);
    assert!(memory.each > 0);
    driver::type_command(&front.app, second, "exit").unwrap();
    front.run_until("the end of the second shell", |_| terminal::backend(second).is_none());
    assert_eq!(front.app.model().tabs.len(), 1);

    a_shell_that_fails_at_once_stays(&mut front, &Settings::load(&store), first);
    a_tab_closes_without_a_question_at_the_prompt(&mut front, &Settings::load(&store));

    // Nobody runs in a terminal that is gone.
    assert_eq!(front.command(second, TerminalCommand::Reset), []);
    front.update(|_| vec![Effect::Stop(first)]);
    assert!(terminal::backend(first).is_none());
}
