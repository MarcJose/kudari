// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! What AI agents may do in Kudari, whatever the way they reach it.
//!
//! Three settings under Settings → Security decide: reading the terminals, controlling them,
//! and whether the user confirms every command. While commands need confirmation, an agent
//! types only at the shell prompt and never presses Return, so nothing runs that the user
//! has not seen. On top of the settings, the user allows each new agent: an agent is one
//! connection, normally one `kudari mcp`, and the answer holds until it disconnects.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::app::{App, Effect, Host};
use crate::i18n::{tr, tr_arg};
use crate::input::{self, Key, Modifiers};
use crate::process;
use crate::sessions::{SessionId, SessionType, TerminalId};

/// The longest text an agent can type at once, in characters.
pub const MAX_TEXT: usize = 4096;
/// The most lines an agent can read at once.
pub const MAX_LINES: u32 = 10_000;

/// The most text that one reading of a terminal gives, in bytes: lines of a terminal can be
/// very long, and an answer must stay well below the 16 MiB of a line of the connection,
/// which JSON makes longer still.
pub const MAX_READ: usize = 4 * 1024 * 1024;

/// `text` with no more than [`MAX_READ`] bytes: the newest lines, from the start of a line.
fn bounded_text(text: String) -> String {
    if text.len() <= MAX_READ {
        return text;
    }
    let mut start = text.len() - MAX_READ;
    while !text.is_char_boundary(start) {
        start += 1;
    }
    let start = text[start..].find('\n').map_or(start, |line| start + line + 1);
    text[start..].to_string()
}
/// `text` with a note on top of the lines that a reading left out, so that the agent does not
/// take what it got for all there is.
fn with_left_out(text: String, left_out: usize) -> String {
    if left_out == 0 {
        return text;
    }
    let most = MAX_READ / (1024 * 1024);
    format!("[{left_out} lines before these are left out: a reading gives at most {most} MiB]\n{text}")
}

/// The longest tab title an agent can set.
pub const MAX_TITLE: usize = 200;

/// The keys an agent can press. Return is not among them: it runs a command, which only
/// `sendText` with `execute` does, and only when the user does not confirm commands.
pub const KEYS: [&str; 16] = [
    "ctrl+c",
    "ctrl+d",
    "ctrl+l",
    "ctrl+z",
    "escape",
    "tab",
    "backspace",
    "delete",
    "up",
    "down",
    "left",
    "right",
    "home",
    "end",
    "page_up",
    "page_down",
];

/// What the terminal receives for a key of [`KEYS`].
#[must_use]
pub fn key_bytes(name: &str, app_cursor: bool) -> Option<Vec<u8>> {
    let control = |byte: u8| Some(vec![byte]);
    let key = match name {
        "ctrl+c" => return control(0x03),
        "ctrl+d" => return control(0x04),
        "ctrl+l" => return control(0x0c),
        "ctrl+z" => return control(0x1a),
        "escape" => Key::Escape,
        "tab" => Key::Tab,
        "backspace" => Key::Backspace,
        "delete" => Key::Delete,
        "home" => Key::Home,
        "end" => Key::End,
        "left" => Key::Left,
        "up" => Key::Up,
        "right" => Key::Right,
        "down" => Key::Down,
        "page_up" => Key::PageUp,
        "page_down" => Key::PageDown,
        _ => return None,
    };
    input::key_sequence(key, Modifiers::NONE, app_cursor).map(String::into_bytes)
}

/// Why a text cannot be typed as it is.
#[must_use]
pub fn text_refusal(text: &str) -> Option<String> {
    if text.is_empty() {
        Some("The text is empty.".to_string())
    } else if text.chars().count() > MAX_TEXT {
        Some(format!("The text is longer than {MAX_TEXT} characters."))
    } else if text.chars().any(char::is_control) {
        Some(
            "The text contains control characters, such as line breaks or tabs. Type one line \
             at a time, and press keys with send_key."
                .to_string(),
        )
    } else {
        None
    }
}

const LOCKED: &str = "The user has locked keyboard input in this terminal.";
const BUSY: &str = "A program is running in this terminal. While Kudari asks before running the \
                    commands of agents, they can type only at the shell prompt; ctrl+c stops the program.";
const NOT_EDITING: &str = "The shell is not editing a command line now, for example while a script asks a \
                           question. While Kudari asks before running the commands of agents, they type \
                           only into the line editor of the shell, which bash, zsh and fish show with \
                           bracketed paste and PowerShell with the marks of the shell integration of \
                           Kudari, outside the vi mode of PSReadLine; shells without either, such as \
                           dash or the Command Prompt, need the user to switch off the confirmation of \
                           commands.";
const ESCAPE: &str = "escape could form a key binding of the shell together with what follows, such as \
                      Alt+A, which runs the line in zsh, so it needs the user to switch off the \
                      confirmation of commands.";

/// What an agent needs to know about a terminal before it types.
#[derive(Clone, Copy)]
pub struct Prompt {
    /// The user confirms the commands of agents.
    pub confirm: bool,
    /// A program other than the shell runs in the foreground.
    pub busy: bool,
    /// The line editor of the shell is active: the terminal is in bracketed paste mode, or
    /// the marks of the shell say that the user types a command.
    pub editing: bool,
    /// The program asked for bracketed paste, so text goes in as a paste.
    pub bracketed: bool,
    pub keyboard_input: bool,
}

/// Why an agent may not type into a terminal now. While commands need confirmation, it
/// types only into the line editor of the shell: the shell is in the foreground, and it
/// edits a command line rather than running a script that reads a key.
#[must_use]
pub fn typing_refusal(prompt: Prompt) -> Option<&'static str> {
    if !prompt.keyboard_input {
        Some(LOCKED)
    } else if prompt.confirm && prompt.busy {
        Some(BUSY)
    } else if prompt.confirm && !prompt.editing {
        Some(NOT_EDITING)
    } else {
        None
    }
}

/// Why an agent may not press `key` now. Ctrl+C only stops what runs, so it always works;
/// Ctrl+D would end the shell, and Escape starts the Alt bindings of line editors, so both
/// need commands without confirmation.
#[must_use]
pub fn key_refusal(key: &str, prompt: Prompt) -> Option<String> {
    if !KEYS.contains(&key) {
        return Some(format!("Unknown key {key:?}; the keys are {}.", KEYS.join(", ")));
    }
    if !prompt.keyboard_input {
        return Some(LOCKED.to_string());
    }
    if key == "ctrl+c" {
        return None;
    }
    if prompt.confirm && key == "ctrl+d" {
        return Some(
            "ctrl+d could end the shell, so it needs the user to switch off the confirmation of \
             commands."
                .to_string(),
        );
    }
    if prompt.confirm && key == "escape" {
        return Some(ESCAPE.to_string());
    }
    typing_refusal(prompt).map(str::to_string)
}

/// What to write for a text, and what to tell the agent about it. A line editor that asked
/// for bracketed paste gets the text as a paste, so it inserts it literally instead of
/// treating characters as key bindings, as the command mode of vi would. Without it, the text
/// goes in as keys only where the signed marks of PowerShell say that `PSReadLine` edits the
/// line, which marks no command line in its vi mode, and inserts printable keys elsewhere.
#[must_use]
pub fn typed(text: &str, execute: bool, confirm: bool, bracketed: bool) -> (Vec<u8>, &'static str) {
    let mut bytes = Vec::with_capacity(text.len() + 13);
    if bracketed {
        bytes.extend_from_slice(b"\x1b[200~");
    }
    bytes.extend_from_slice(text.as_bytes());
    if bracketed {
        bytes.extend_from_slice(b"\x1b[201~");
    }
    let outcome = match (execute, confirm) {
        (false, _) => "Typed the text.",
        (true, true) => {
            "Typed the command. Kudari asks before running the commands of agents, so it runs \
             when the user presses Return in the terminal; read the terminal to see when it did."
        }
        (true, false) => {
            bytes.push(b'\r');
            "Typed and ran the command."
        }
    };
    (bytes, outcome)
}

/// What the user decided about an agent.
#[derive(Debug, PartialEq, Eq)]
pub enum Decision {
    Allowed,
    Denied,
    /// The user is being asked, about this agent or another one.
    Waiting,
    /// Nobody is being asked yet, so the user should be asked about this agent now.
    Ask,
}

/// The agents the user allowed or denied, by the name of their connection, such as the
/// unique name on D-Bus. Names are never reused, so a program that connects later has to
/// ask for itself.
#[derive(Default)]
pub struct Access {
    allowed: BTreeSet<String>,
    denied: BTreeSet<String>,
    asking: Option<String>,
}

impl Access {
    /// What applies to `agent`. Only one agent is asked about at a time; the others wait.
    pub fn check(&mut self, agent: &str) -> Decision {
        if self.allowed.contains(agent) {
            Decision::Allowed
        } else if self.denied.contains(agent) {
            Decision::Denied
        } else if self.asking.is_some() {
            Decision::Waiting
        } else {
            self.asking = Some(agent.to_string());
            Decision::Ask
        }
    }

    /// The agent the user is being asked about.
    #[must_use]
    pub fn asking(&self) -> Option<&str> {
        self.asking.as_deref()
    }

    /// Records the answer about `agent`, unless the question was withdrawn meanwhile.
    pub fn answer(&mut self, agent: &str, allowed: bool) -> bool {
        if self.asking.as_deref() != Some(agent) {
            return false;
        }
        self.asking = None;
        let decided = agent.to_string();
        if allowed {
            self.allowed.insert(decided);
        } else {
            self.denied.insert(decided);
        }
        true
    }

    /// Whether `agent` asked for access: allowed, denied or being asked about.
    #[must_use]
    pub fn knows(&self, agent: &str) -> bool {
        self.allowed.contains(agent) || self.denied.contains(agent) || self.asking.as_deref() == Some(agent)
    }

    /// Forgets an agent that disconnected. Returns whether the user was being asked about it.
    pub fn gone(&mut self, agent: &str) -> bool {
        self.allowed.remove(agent);
        self.denied.remove(agent);
        if self.asking.as_deref() == Some(agent) {
            self.asking = None;
            true
        } else {
            false
        }
    }

    /// Ends the access of the allowed agents. They are not asked about again.
    pub fn revoke(&mut self) {
        let allowed = std::mem::take(&mut self.allowed);
        self.denied.extend(allowed);
    }

    /// Forgets every answer. Returns whether the user was being asked.
    pub fn clear(&mut self) -> bool {
        self.allowed.clear();
        self.denied.clear();
        self.asking.take().is_some()
    }

    /// Whether any agent may use Kudari.
    #[must_use]
    pub fn active(&self) -> bool {
        !self.allowed.is_empty()
    }
}

/// The program behind an agent, as the question names it.
#[derive(Clone, Copy, Debug, Default)]
pub struct Asker<'a> {
    /// The name of the program, which it chooses itself.
    pub name: Option<&'a str>,
    /// Where its program lies, where the system tells it.
    pub path: Option<&'a Path>,
    /// That place is a folder for downloads or for temporary files.
    pub unusual: bool,
    /// Its process and the parents of it, first to last; empty where it is not known.
    pub ancestors: &'a [u32],
}

/// The program that asked as an agent, as the front ends find it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Caller {
    pub program: Option<String>,
    pub path: Option<PathBuf>,
    /// The processes that it was started from.
    pub ancestors: Vec<u32>,
}

impl Caller {
    /// The one with the process `id`, or the program that started it where that is Kudari itself, as
    /// `kudari mcp`.
    #[must_use]
    pub fn of(id: u32) -> Self {
        let own = std::env::current_exe().ok();
        Self {
            program: process::program(id, own.as_deref()),
            path: process::program_path(id, own.as_deref()),
            ancestors: process::ancestors(id),
        }
    }

    /// What the question to the user says about this program.
    #[must_use]
    pub fn asker(&self) -> Asker<'_> {
        let path = self.path.as_deref();
        Asker {
            name: self.program.as_deref(),
            path,
            unusual: path.is_some_and(|path| lies_in(path, &unusual_folders())),
            ancestors: &self.ancestors,
        }
    }
}

/// The folders for downloads and temporary files of this user, where programs come that
/// nobody installed.
#[must_use]
pub fn unusual_folders() -> Vec<PathBuf> {
    let variable = |name: &str| {
        std::env::var_os(name)
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
    };
    if cfg!(windows) {
        let mut folders: Vec<PathBuf> = ["TEMP", "TMP"].iter().filter_map(|name| variable(name)).collect();
        folders.extend(variable("USERPROFILE").map(|home| home.join("Downloads")));
        folders.extend(variable("LOCALAPPDATA").map(|local| local.join("Temp")));
        return folders;
    }
    let mut folders: Vec<PathBuf> = ["/tmp", "/var/tmp", "/dev/shm"].iter().map(PathBuf::from).collect();
    folders.extend(
        ["TMPDIR", "XDG_RUNTIME_DIR", "XDG_DOWNLOAD_DIR"]
            .iter()
            .filter_map(|name| variable(name)),
    );
    folders.extend(variable("HOME").map(|home| home.join("Downloads")));
    resolved(folders)
}

/// The same folders, and where they are behind links: the system tells the path of a program
/// without those, and on macOS `/tmp` is one.
fn resolved(mut folders: Vec<PathBuf>) -> Vec<PathBuf> {
    let targets: Vec<PathBuf> = folders.iter().filter_map(|folder| folder.canonicalize().ok()).collect();
    folders.extend(targets);
    folders
}

/// Whether `path` lies in one of `folders`, as Windows compares paths: without regard to
/// case, with either slash. Elsewhere that warns of a little more than it must.
#[must_use]
pub fn lies_in(path: &Path, folders: &[PathBuf]) -> bool {
    let parts = |path: &Path| -> Vec<String> {
        path.to_string_lossy()
            .split(['\\', '/'])
            .filter(|part| !part.is_empty())
            .map(str::to_lowercase)
            .collect()
    };
    let path = parts(path);
    folders.iter().any(|folder| {
        let folder = parts(folder);
        !folder.is_empty() && path.len() > folder.len() && path.starts_with(&folder)
    })
}

/// Where an agent was started, as the chain of the parents of its process tells.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Origin<'a> {
    /// The process is not known.
    #[default]
    Unknown,
    /// In a terminal of Kudari, in the tab with this title.
    Tab(&'a str),
    /// Not in a terminal of Kudari.
    Outside,
}

/// The longest title of a tab that the question shows: a program sets it.
const MOST_TAB_TITLE: usize = 60;

/// A translation with an argument, escaped for the rich text of the question. KDE gives a
/// translation with an argument as rich text, in `<html>`, with the argument escaped; a text
/// without markup on Windows comes as it is, and its argument is escaped here.
fn rich_arg(translate: impl Fn(&str) -> String, argument: &str) -> String {
    let translated = translate(argument);
    if translated.starts_with("<html>") {
        translated
    } else {
        translate(&crate::gettext::escape(argument))
    }
}

/// The text of the question about an agent.
#[must_use]
pub fn question_text(reading: bool, control: bool, asker: Asker, origin: Origin) -> String {
    let wants = match (reading, control) {
        (true, true) => tr("@info", "An AI agent wants to read and control your terminals."),
        (false, true) => tr("@info", "An AI agent wants to control your terminals."),
        _ => tr("@info", "An AI agent wants to read your terminals."),
    };
    // The name is what the program chose itself, and the text says so.
    let name = asker
        .name
        .map(|name| rich_arg(|name| tr_arg("@info", "Its program calls itself %1.", name), name));
    // Its place says more, as the hint of a link shows it, with what does not show as a sign.
    let place = asker.path.map(|path| {
        let shown = crate::view::shown_target(&path.to_string_lossy());
        let place = rich_arg(|shown| tr_arg("@info", "Its program is %1.", shown), &shown);
        if asker.unusual {
            let warning = tr(
                "@info",
                "It lies in a folder for downloads or for temporary files, where programs come that nobody installed.",
            );
            format!("{place} {warning}")
        } else {
            place
        }
    });
    // A program cannot make itself the child of a shell of Kudari, but it can leave one.
    let origin = match origin {
        Origin::Unknown => None,
        Origin::Tab(title) => {
            let title = crate::sessions::bounded_title(title);
            let mut cut: String = title.chars().take(MOST_TAB_TITLE).collect();
            if cut.len() < title.len() {
                cut.push('…');
            }
            Some(rich_arg(
                |title| tr_arg("@info", "It was started in the tab \"%1\" of Kudari.", title),
                &cut,
            ))
        }
        Origin::Outside => Some(tr("@info", "It was not started in a terminal of Kudari.")),
    };
    let advice = tr(
        "@info",
        "Allow this only if you started the agent yourself. Its access lasts until the agent ends, or until you end it with the eye button in the bar.",
    );
    // KDE gives translations with arguments as rich text, with the argument escaped.
    let inner = |text: &str| -> String {
        text.strip_prefix("<html>")
            .and_then(|rest| rest.strip_suffix("</html>"))
            .unwrap_or(text)
            .to_string()
    };
    let about: Vec<String> = [name, origin].into_iter().flatten().map(|text| inner(&text)).collect();
    let first = std::iter::once(inner(&wants))
        .chain(about)
        .collect::<Vec<_>>()
        .join(" ");
    let place = place.map_or_default(|place| format!("<p>{}</p>", inner(&place)));
    format!("<html><p>{first}</p>{place}<p>{}</p></html>", inner(&advice))
}

/// A running terminal, as agents use it.
pub trait Terminal {
    /// Columns and lines.
    fn size(&self) -> (usize, usize);
    /// The title in the `TitleFormat` setting, for a terminal of `session`.
    fn title(&self, format: &str, session: SessionId) -> String;
    /// Where the program in the foreground works, or else the shell.
    fn working_directory(&self) -> Option<PathBuf>;
    /// The program in the foreground.
    fn process_name(&self) -> Option<String>;
    /// The process id of the shell, to tell an agent started in it.
    fn shell_pid(&self) -> Option<u32> {
        None
    }
    /// A program other than the shell runs in the foreground.
    fn is_busy(&self) -> bool;
    /// The line editor of the shell is active: the terminal is in bracketed paste mode.
    fn bracketed_paste(&self) -> bool;
    /// The marks of the shell say that the user types a command; see
    /// [`crate::marks::Marks::at_command_line`].
    fn at_command_line(&self) -> bool;
    /// The program asked for the cursor keys of applications.
    fn app_cursor(&self) -> bool;
    /// The last `lines` lines, or the screen for zero, in about `most` bytes, and how many of
    /// the lines asked for it left out for that.
    fn recent_text(&self, lines: usize, most: usize) -> (String, usize);
    /// Writes as if the user typed, which scrolls to the bottom.
    fn write_user_input(&self, bytes: Vec<u8>);
}

/// What an agent asks for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Request {
    /// The sessions and their terminals, as JSON.
    Terminals,
    /// The last lines of a terminal; `-1` is the active terminal, as in the other interfaces.
    Read { terminal: i32, lines: u32 },
    /// Types one line, and with `execute` also Return, unless the user confirms commands.
    Type { terminal: i32, text: String, execute: bool },
    /// Presses one of [`KEYS`].
    Key { terminal: i32, key: String },
    /// Opens a session for the agent, which it may close again. Answers with the ids of
    /// the session and its terminal, as JSON.
    Open { title: String },
    /// Closes a session the agent opened.
    Close { session: SessionId },
}

/// Why a request failed, with a sentence for the agent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// The settings or the user do not allow it.
    Denied(String),
    /// The user is being asked about the agent, which should try again in a moment.
    Waiting,
    /// The request is wrong.
    Invalid(String),
    /// Kudari cannot do it now.
    Failed(String),
    /// The window did not get to it in time, and never does. It may be putting the question about the
    /// agent on the screen.
    Busy,
}

const WAITING: &str = "Kudari is asking the user whether this agent may use it. Ask the user to answer \
                       the question of Kudari.";
const DENIED: &str = "The user did not allow this agent to use Kudari, or ended its access. Kudari asks \
                      again when the agent connects anew.";

impl Error {
    /// The sentence that the agent reads.
    #[must_use]
    pub fn message(&self) -> &str {
        match self {
            Self::Denied(text) | Self::Invalid(text) | Self::Failed(text) => text,
            Self::Waiting => WAITING,
            Self::Busy => "Kudari did not answer in time.",
        }
    }
}

fn switched_off(what: &str) -> Error {
    Error::Denied(format!(
        "{what} is switched off in Kudari. The user can switch it on under Settings → Security → AI Agents."
    ))
}

impl App {
    /// Answers a request of `agent`, the name of its connection, or of a caller without a
    /// name, which is refused. The first request of an agent asks the user.
    pub fn agent_request(
        &mut self,
        agent: Option<&str>,
        request: Request,
        host: &dyn Host,
    ) -> (Result<String, Error>, Vec<Effect>) {
        let mut effects = Vec::new();
        let reading = matches!(request, Request::Terminals | Request::Read { .. });
        let result = self
            .admit(agent, reading, &mut effects)
            .and_then(|agent| self.serve_agent(&agent, request, host, &mut effects));
        (result, effects)
    }

    /// The name of the agent, if it may make the request.
    fn admit(&mut self, agent: Option<&str>, reading: bool, effects: &mut Vec<Effect>) -> Result<String, Error> {
        if reading && !self.settings().allow_agent_reading {
            return Err(switched_off("Reading terminals"));
        }
        if !reading && !self.settings().allow_agent_control {
            return Err(switched_off("Controlling terminals"));
        }
        let agent = agent.ok_or_else(|| Error::Denied(DENIED.to_string()))?;
        match self.agents_mut().check(agent) {
            Decision::Allowed => Ok(agent.to_string()),
            Decision::Denied => Err(Error::Denied(DENIED.to_string())),
            Decision::Waiting => Err(Error::Waiting),
            Decision::Ask => {
                effects.push(Effect::AskAgent(agent.to_string()));
                Err(Error::Waiting)
            }
        }
    }

    fn serve_agent(
        &mut self,
        agent: &str,
        request: Request,
        host: &dyn Host,
        effects: &mut Vec<Effect>,
    ) -> Result<String, Error> {
        match request {
            Request::Terminals => Ok(self.terminals_json(host).to_string()),
            Request::Read { terminal, lines } => {
                let (_, running) = self.running(terminal, host)?;
                let (text, left_out) = running.recent_text(lines.min(MAX_LINES) as usize, MAX_READ);
                Ok(bounded_text(with_left_out(text, left_out)))
            }
            Request::Type {
                terminal,
                text,
                execute,
            } => {
                if let Some(refusal) = text_refusal(&text) {
                    return Err(Error::Invalid(refusal));
                }
                let (id, running) = self.running(terminal, host)?;
                let state = self.prompt(id, running.as_ref());
                if let Some(refusal) = typing_refusal(state) {
                    return Err(Error::Denied(refusal.to_string()));
                }
                let (bytes, outcome) = typed(&text, execute, state.confirm, state.bracketed);
                running.write_user_input(bytes);
                Ok(outcome.to_string())
            }
            Request::Key { terminal, key } => {
                let (id, running) = self.running(terminal, host)?;
                if let Some(refusal) = key_refusal(&key, self.prompt(id, running.as_ref())) {
                    return Err(Error::Denied(refusal));
                }
                if let Some(bytes) = key_bytes(&key, running.app_cursor()) {
                    running.write_user_input(bytes);
                }
                Ok(String::new())
            }
            Request::Open { title } => {
                if title.chars().count() > MAX_TITLE
                    || title
                        .chars()
                        .any(|character| character.is_control() || crate::sessions::sets_direction(character))
                {
                    return Err(Error::Invalid(format!(
                        "A title has at most {MAX_TITLE} characters, and no control characters or \
                         marks of the direction of text."
                    )));
                }
                if !self.has_room_for_session() {
                    return Err(Error::Failed(format!(
                        "Kudari has {} sessions, as many as programs may open.",
                        crate::app::MAX_SESSIONS
                    )));
                }
                // Behind the tabs: the user may be typing elsewhere, a password even, which
                // must not go on in the new session that the agent reads.
                let (session, added) = self.add_session_behind(SessionType::Single, host);
                effects.extend(added);
                self.add_agent_session(session, agent);
                if !title.is_empty() {
                    self.stack_mut().set_tab_title(session, &title, true);
                    effects.push(Effect::Publish);
                }
                let terminal = self.stack().session(session).map_or(-1, |found| found.active_terminal);
                Ok(json!({ "session": session, "terminal": terminal }).to_string())
            }
            Request::Close { session } => {
                // Not those of another agent either, which the user may have allowed for
                // something else.
                if self.agent_session_owner(session) != Some(agent) {
                    return Err(Error::Denied(
                        "Agents may close only the sessions they opened themselves.".to_string(),
                    ));
                }
                // A session the user protected would only ask the user, while the agent took
                // the answer for done; the protection is the user's decision.
                if self.stack().session(session).is_some_and(|found| !found.closable) {
                    return Err(Error::Denied(
                        "The user protected this session from closing; ask the user to close it.".to_string(),
                    ));
                }
                effects.extend(self.remove_session(session));
                Ok(String::new())
            }
        }
    }

    /// The terminal an agent means, with its program.
    fn running(&self, terminal: i32, host: &dyn Host) -> Result<(TerminalId, std::sync::Arc<dyn Terminal>), Error> {
        let found = if terminal == -1 {
            self.stack().active().map(|session| session.active_terminal)
        } else {
            Some(terminal).filter(|id| self.stack().session_for_terminal(*id).is_some())
        };
        let id = found
            .ok_or_else(|| Error::Invalid(format!("There is no terminal {terminal}; list_terminals names them.")))?;
        let running = host
            .terminal(id)
            .ok_or_else(|| Error::Failed("The terminal is still starting; try again in a moment.".to_string()))?;
        Ok((id, running))
    }

    fn keyboard_input(&self, terminal: TerminalId) -> bool {
        self.accepts_keyboard(terminal)
    }

    fn prompt(&self, terminal: TerminalId, running: &dyn Terminal) -> Prompt {
        Prompt {
            confirm: self.settings().confirm_agent_commands,
            busy: running.is_busy(),
            editing: running.bracketed_paste() || running.at_command_line(),
            bracketed: running.bracketed_paste(),
            keyboard_input: self.keyboard_input(terminal),
        }
    }

    /// The sessions in the order of their tabs, with their terminals.
    fn terminals_json(&self, host: &dyn Host) -> Value {
        let active = self.stack().active_id();
        let format = &self.settings().title_format;
        let sessions: Vec<Value> = self
            .stack()
            .tabs()
            .iter()
            .filter_map(|id| self.stack().session(*id))
            .map(|session| {
                let terminals: Vec<Value> = session
                    .terminal_ids()
                    .into_iter()
                    .map(|id| {
                        let active = id == session.active_terminal;
                        let keyboard = self.keyboard_input(id);
                        let Some(running) = host.terminal(id) else {
                            return json!({ "id": id, "active": active, "keyboard_input": keyboard, "starting": true });
                        };
                        let (columns, lines) = running.size();
                        json!({
                            "id": id,
                            "active": active,
                            "keyboard_input": keyboard,
                            "title": running.title(format, session.id),
                            "directory": running.working_directory(),
                            "process": running.process_name(),
                            "busy": running.is_busy(),
                            "columns": columns,
                            "lines": lines,
                        })
                    })
                    .collect();
                json!({
                    "id": session.id,
                    "title": self.stack().tab_title(session.id).unwrap_or_default(),
                    "active": Some(session.id) == active,
                    "closable": session.closable,
                    "opened_by_agent": self.is_agent_session(session.id),
                    "terminals": terminals,
                })
            })
            .collect();
        json!({ "sessions": sessions })
    }

    /// The text of the question about `agent`, which comes from `asker`, or `None` if the
    /// user is no longer to be asked about it.
    #[must_use]
    pub fn agent_question(&self, agent: &str, asker: Asker, host: &dyn Host) -> Option<String> {
        if self.agents().asking() != Some(agent) {
            return None;
        }
        let settings = self.settings();
        let origin = self.origin(asker.ancestors, host);
        Some(question_text(
            settings.allow_agent_reading,
            settings.allow_agent_control,
            asker,
            origin,
        ))
    }

    /// The tab whose terminal has one of `ancestors` as its shell.
    fn origin(&self, ancestors: &[u32], host: &dyn Host) -> Origin<'_> {
        if ancestors.is_empty() {
            return Origin::Unknown;
        }
        self.stack()
            .tabs()
            .iter()
            .filter_map(|id| self.stack().session(*id))
            .find(|session| {
                session.terminal_ids().into_iter().any(|terminal| {
                    host.terminal(terminal)
                        .and_then(|running| running.shell_pid())
                        .is_some_and(|shell| ancestors.contains(&shell))
                })
            })
            .map_or(Origin::Outside, |session| {
                Origin::Tab(self.stack().tab_title(session.id).unwrap_or_default())
            })
    }

    /// The user answered the question about `agent`.
    pub fn agent_answered(&mut self, agent: &str, allowed: bool) -> Vec<Effect> {
        if self.agents_mut().answer(agent, allowed) {
            vec![Effect::AgentAccess(self.agents().active())]
        } else {
            Vec::new()
        }
    }

    /// A connection ended; if it was an agent, its access ends with it.
    pub fn agent_gone(&mut self, agent: &str) -> Vec<Effect> {
        // Most connections that end on the bus never were agents.
        if !self.agents().knows(agent) {
            return Vec::new();
        }
        let mut effects = Vec::new();
        if self.agents_mut().gone(agent) {
            effects.push(Effect::CloseAgentQuestion);
        }
        effects.push(Effect::AgentAccess(self.agents().active()));
        effects
    }

    /// The user ended the access of the agents.
    pub fn revoke_agents(&mut self) -> Vec<Effect> {
        self.agents_mut().revoke();
        vec![Effect::AgentAccess(false)]
    }

    /// The settings for agents changed, so every agent has to ask again.
    pub fn forget_agents(&mut self) -> Vec<Effect> {
        let mut effects = Vec::new();
        if self.agents_mut().clear() {
            effects.push(Effect::CloseAgentQuestion);
        }
        effects.push(Effect::AgentAccess(false));
        effects
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_name_of_the_program_is_text_in_the_question() {
        // As on Windows: the translation comes without <html>, the name is escaped here.
        let question = question_text(
            true,
            false,
            Asker {
                name: Some("a<p>&b"),
                ..Asker::default()
            },
            Origin::Unknown,
        );
        assert!(
            question.contains("Its program calls itself a&lt;p&gt;&amp;b."),
            "{question}"
        );
        assert_eq!(question.matches("<p>").count(), 2, "{question}");
    }

    #[test]
    fn the_question_tells_whether_the_agent_was_started_in_a_tab() {
        let ask = |origin| question_text(true, false, Asker::default(), origin);
        let tab = ask(Origin::Tab("<b>build</b>"));
        assert!(
            tab.contains("It was started in the tab \"&lt;b&gt;build&lt;/b&gt;\" of Kudari."),
            "{tab}"
        );
        let long = "x".repeat(200);
        let cut = ask(Origin::Tab(&long));
        assert!(cut.contains(&format!("\"{}…\"", "x".repeat(MOST_TAB_TITLE))), "{cut}");
        let outside = ask(Origin::Outside);
        assert!(
            outside.contains("It was not started in a terminal of Kudari."),
            "{outside}"
        );
        let unknown = ask(Origin::Unknown);
        assert!(!unknown.contains("It was"), "{unknown}");
        // One paragraph for what the agent wants and where it comes from, one of advice.
        assert_eq!(tab.matches("<p>").count(), 2, "{tab}");
    }

    #[test]
    fn the_place_of_the_program_shows_as_text_in_the_question() {
        // A mark of direction would turn the end of the name round: it shows as a sign.
        let path = Path::new("C:\\Users\\u\\Tools\\cl<a>ude\u{202e}exe.txt");
        let question = |unusual| {
            let asker = Asker {
                name: Some("claude"),
                path: Some(path),
                unusual,
                ancestors: &[],
            };
            question_text(true, false, asker, Origin::Unknown)
        };
        let usual = question(false);
        assert!(
            usual.contains("Its program is C:\\Users\\u\\Tools\\cl&lt;a&gt;ude\u{fffd}exe.txt."),
            "{usual}"
        );
        assert!(!usual.contains("downloads"), "{usual}");
        assert_eq!(usual.matches("<p>").count(), 3, "{usual}");
        let unusual = question(true);
        assert!(
            unusual.contains("a folder for downloads or for temporary files"),
            "{unusual}"
        );
        // Without a place, as under KDE, the question stays as it was.
        let unnamed = question_text(true, false, Asker::default(), Origin::Unknown);
        assert!(!unnamed.contains("Its program"), "{unnamed}");
        assert_eq!(unnamed.matches("<p>").count(), 2, "{unnamed}");
    }

    #[cfg(unix)]
    #[test]
    fn programs_in_temporary_folders_are_unusual_on_linux() {
        let folders = unusual_folders();
        assert!(lies_in(Path::new("/tmp/agent"), &folders));
        assert!(lies_in(Path::new("/dev/shm/x/agent"), &folders));
        assert!(!lies_in(Path::new("/usr/bin/node"), &folders));
    }

    #[cfg(unix)]
    #[test]
    fn a_folder_behind_a_link_is_unusual_as_well() {
        let base = std::env::temp_dir().join(format!("kudari-unusual-{}", std::process::id()));
        let (target, link) = (base.join("target"), base.join("link"));
        std::fs::create_dir_all(&target).unwrap();
        std::os::unix::fs::symlink(&target, &link).unwrap();
        // The system names a program by the folder that it is really in.
        let program = target.canonicalize().unwrap().join("agent");
        assert!(lies_in(&program, &resolved(vec![link])));
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn a_program_lies_in_a_folder_as_windows_compares_paths() {
        let folders = [
            PathBuf::from("C:\\Users\\U\\downloads"),
            PathBuf::from("C:/Users/u/AppData/Local/Temp"),
        ];
        assert!(lies_in(Path::new("C:\\Users\\u\\Downloads\\agent.exe"), &folders));
        assert!(lies_in(
            Path::new("C:\\Users\\u\\AppData\\Local\\Temp\\x\\agent.exe"),
            &folders
        ));
        // A folder with the same start is another folder, and the folder is no program in it.
        assert!(!lies_in(Path::new("C:\\Users\\u\\DownloadsOld\\agent.exe"), &folders));
        assert!(!lies_in(Path::new("C:\\Users\\u\\Downloads"), &folders));
        assert!(!lies_in(Path::new("C:\\Program Files\\Agent\\agent.exe"), &folders));
        assert!(!lies_in(Path::new("C:\\agent.exe"), &[PathBuf::new()]));
    }

    #[test]
    fn a_long_reading_keeps_the_newest_lines() {
        let line = format!("{}\n", "ä".repeat(1000));
        let text = line.repeat(MAX_READ / line.len() + 100) + "last";
        let bounded = bounded_text(text.clone());
        assert!(bounded.len() <= MAX_READ);
        assert!(bounded.ends_with("last"));
        // From the start of a line.
        assert!(bounded.starts_with('ä'));
        assert_eq!(bounded_text("short".to_string()), "short");
    }

    #[test]
    fn a_reading_that_left_lines_out_says_so_on_top() {
        assert_eq!(with_left_out("text".into(), 0), "text");
        assert_eq!(
            with_left_out("text".into(), 5),
            "[5 lines before these are left out: a reading gives at most 4 MiB]\ntext"
        );
    }

    #[test]
    fn every_key_has_bytes() {
        for key in KEYS {
            assert!(key_bytes(key, false).is_some_and(|bytes| !bytes.is_empty()), "{key}");
        }
        assert_eq!(key_bytes("up", false).unwrap(), b"\x1b[A");
        assert_eq!(key_bytes("up", true).unwrap(), b"\x1bOA");
        assert_eq!(key_bytes("ctrl+c", true).unwrap(), b"\x03");
        assert_eq!(key_bytes("backspace", false).unwrap(), b"\x7f");
        assert_eq!(key_bytes("page_down", false).unwrap(), b"\x1b[6~");
        assert_eq!(key_bytes("enter", false), None);
        assert_eq!(key_bytes("return", false), None);
    }

    #[test]
    fn only_plain_lines_are_typed() {
        assert_eq!(text_refusal("ls -l"), None);
        assert_eq!(text_refusal("echo grüße ✓"), None);
        assert!(text_refusal("").is_some());
        for text in ["ls\n", "ls\rrm", "a\tb", "\x1b[201~", "\u{9b}2J", "x\x7f"] {
            assert!(text_refusal(text).is_some(), "{text:?}");
        }
        assert_eq!(text_refusal(&"a".repeat(MAX_TEXT)), None);
        assert!(text_refusal(&"a".repeat(MAX_TEXT + 1)).is_some());
    }

    /// A shell at its prompt, with confirmation on.
    const AT_PROMPT: Prompt = Prompt {
        confirm: true,
        busy: false,
        editing: true,
        bracketed: true,
        keyboard_input: true,
    };

    #[test]
    fn confirmation_keeps_agents_at_the_prompt() {
        assert_eq!(typing_refusal(AT_PROMPT), None);
        assert_eq!(
            typing_refusal(Prompt {
                busy: true,
                ..AT_PROMPT
            }),
            Some(BUSY)
        );
        // A script of the shell reading a key: the shell runs, but edits no command line.
        assert_eq!(
            typing_refusal(Prompt {
                editing: false,
                bracketed: false,
                ..AT_PROMPT
            }),
            Some(NOT_EDITING)
        );
        let unconfirmed = Prompt {
            confirm: false,
            busy: true,
            editing: false,
            bracketed: false,
            ..AT_PROMPT
        };
        assert_eq!(typing_refusal(unconfirmed), None);
        assert_eq!(
            typing_refusal(Prompt {
                keyboard_input: false,
                ..unconfirmed
            }),
            Some(LOCKED)
        );
    }

    #[test]
    fn keys_follow_the_same_rules() {
        let unconfirmed = Prompt {
            confirm: false,
            ..AT_PROMPT
        };
        let running = Prompt {
            busy: true,
            ..AT_PROMPT
        };
        assert!(key_refusal("enter", unconfirmed).unwrap().contains("ctrl+c"));
        // Stopping a program always works, unless the user locked the terminal.
        assert_eq!(key_refusal("ctrl+c", running), None);
        let locked = Prompt {
            keyboard_input: false,
            ..unconfirmed
        };
        assert_eq!(key_refusal("ctrl+c", locked).as_deref(), Some(LOCKED));
        assert!(key_refusal("ctrl+d", AT_PROMPT).is_some());
        assert_eq!(
            key_refusal(
                "ctrl+d",
                Prompt {
                    busy: true,
                    ..unconfirmed
                }
            ),
            None
        );
        // Escape and a letter would make Alt bindings, such as Alt+A, which runs the line in zsh.
        assert_eq!(key_refusal("escape", AT_PROMPT).as_deref(), Some(ESCAPE));
        assert_eq!(key_refusal("escape", unconfirmed), None);
        assert_eq!(key_refusal("up", AT_PROMPT), None);
        assert_eq!(key_refusal("up", running).as_deref(), Some(BUSY));
        assert_eq!(
            key_refusal(
                "tab",
                Prompt {
                    editing: false,
                    bracketed: false,
                    ..AT_PROMPT
                }
            )
            .as_deref(),
            Some(NOT_EDITING)
        );
    }

    #[test]
    fn the_user_decides_about_each_agent() {
        let mut access = Access::default();
        assert_eq!(access.check(":1.5"), Decision::Ask);
        // One question at a time: the first agent and the others wait for the answer.
        assert_eq!(access.check(":1.5"), Decision::Waiting);
        assert_eq!(access.check(":1.6"), Decision::Waiting);
        assert!(!access.answer(":1.6", true));
        assert!(access.answer(":1.5", true));
        assert!(access.active());
        assert_eq!(access.check(":1.5"), Decision::Allowed);
        // An allowed agent does not let in a program that connects later.
        assert_eq!(access.check(":1.6"), Decision::Ask);
        assert!(access.answer(":1.6", false));
        assert_eq!(access.check(":1.6"), Decision::Denied);
        assert!(!access.answer(":1.6", true));
        assert_eq!(access.check(":1.6"), Decision::Denied);
    }

    #[test]
    fn access_ends_with_the_agent_or_the_user() {
        let mut access = Access::default();
        access.check(":1.5");
        access.answer(":1.5", true);
        access.revoke();
        assert!(!access.active());
        assert_eq!(access.check(":1.5"), Decision::Denied);
        assert!(!access.gone(":1.5"));
        assert_eq!(access.check(":1.7"), Decision::Ask);
        // A withdrawn question takes no late answer.
        assert!(access.gone(":1.7"));
        assert!(!access.answer(":1.7", true));
        assert_eq!(access.check(":1.8"), Decision::Ask);
        assert!(access.clear());
        assert!(!access.answer(":1.8", true));
        assert_eq!(access.check(":1.8"), Decision::Ask);
        access.answer(":1.8", true);
        assert!(!access.clear());
        assert_eq!(access.check(":1.8"), Decision::Ask);
    }

    #[test]
    fn return_is_left_to_the_user_while_commands_need_confirmation() {
        assert_eq!(typed("ls", false, false, false).0, b"ls");
        assert_eq!(typed("ls", true, true, false).0, b"ls");
        assert!(typed("ls", true, true, true).1.contains("presses Return"));
        assert_eq!(
            typed("ls", true, false, false),
            (b"ls\r".to_vec(), "Typed and ran the command.")
        );
    }

    #[test]
    fn line_editors_get_the_text_as_a_paste() {
        assert_eq!(typed("ls -l", true, true, true).0, b"\x1b[200~ls -l\x1b[201~");
        assert_eq!(typed("ls", true, false, true).0, b"\x1b[200~ls\x1b[201~\r");
        // The text cannot end the paste early: control characters never get this far.
        assert!(text_refusal("\x1b[201~a").is_some());
    }

    mod requests {
        use std::cell::RefCell;
        use std::collections::HashMap;
        use std::sync::Arc;

        use super::super::*;
        use crate::settings::{Settings, Store};

        #[derive(Default)]
        struct Table(RefCell<HashMap<String, String>>);

        impl Store for Table {
            fn read(&self, _: &str, key: &str, default: &str) -> String {
                self.0.borrow().get(key).cloned().unwrap_or_else(|| default.to_string())
            }

            fn write(&self, _: &str, key: &str, value: &str) {
                self.0.borrow_mut().insert(key.to_string(), value.to_string());
            }
        }

        #[derive(Default)]
        struct Shell {
            busy: bool,
            editing: bool,
            /// Marks of shell integration say the user types a command.
            marked: bool,
            written: std::sync::Mutex<Vec<u8>>,
        }

        impl Terminal for Shell {
            fn size(&self) -> (usize, usize) {
                (80, 24)
            }

            fn title(&self, format: &str, _session: SessionId) -> String {
                format!("title {format}")
            }

            fn working_directory(&self) -> Option<PathBuf> {
                Some(PathBuf::from("/work"))
            }

            fn process_name(&self) -> Option<String> {
                Some("zsh".into())
            }

            fn shell_pid(&self) -> Option<u32> {
                Some(SHELL)
            }

            fn is_busy(&self) -> bool {
                self.busy
            }

            fn bracketed_paste(&self) -> bool {
                self.editing
            }

            fn at_command_line(&self) -> bool {
                self.marked
            }

            fn app_cursor(&self) -> bool {
                false
            }

            fn recent_text(&self, lines: usize, most: usize) -> (String, usize) {
                assert_eq!(most, MAX_READ);
                (format!("{lines} lines"), 0)
            }

            fn write_user_input(&self, bytes: Vec<u8>) {
                self.written.lock().unwrap().extend(bytes);
            }
        }

        /// The process id of the shell of terminal 0.
        const SHELL: u32 = 4242;

        /// Terminal 0 runs `shell`; the others are still starting.
        struct Running(Arc<Shell>);

        impl Host for Running {
            fn working_directory(&self, _terminal: TerminalId) -> Option<PathBuf> {
                None
            }

            fn has_focus(&self) -> bool {
                true
            }

            fn terminal(&self, terminal: TerminalId) -> Option<std::sync::Arc<dyn Terminal>> {
                (terminal == 0).then(|| self.0.clone() as Arc<dyn Terminal>)
            }
        }

        fn running(busy: bool, editing: bool) -> Running {
            Running(Arc::new(Shell {
                busy,
                editing,
                ..Shell::default()
            }))
        }

        fn app_with(values: &[(&str, &str)]) -> App {
            let table = Table::default();
            table.write("", "FirstRun", "false");
            for (key, value) in values {
                table.write("", key, value);
            }
            let mut app = App::new(Settings::load(&table));
            let _ = app.start();
            app
        }

        /// Reading and control allowed, commands confirmed, and agent `a` let in.
        fn allowed() -> App {
            let mut app = app_with(&[("AllowAgentReading", "true"), ("AllowAgentControl", "true")]);
            let _ = app.agent_request(Some("a"), Request::Terminals, &running(false, true));
            let _ = app.agent_answered("a", true);
            app
        }

        fn ask(app: &mut App, request: Request, host: &Running) -> Result<String, Error> {
            app.agent_request(Some("a"), request, host).0
        }

        #[test]
        fn the_settings_come_first() {
            let mut app = app_with(&[]);
            let (result, effects) = app.agent_request(Some("a"), Request::Terminals, &running(false, true));
            assert!(
                matches!(result, Err(Error::Denied(text)) if text.starts_with("Reading terminals is switched off"))
            );
            assert!(effects.is_empty());
            let (result, _) =
                app.agent_request(Some("a"), Request::Open { title: String::new() }, &running(false, true));
            assert!(matches!(result, Err(Error::Denied(text)) if text.starts_with("Controlling terminals")));
        }

        #[test]
        fn agents_open_no_more_sessions_than_allowed() {
            let mut app = allowed();
            let host = running(false, true);
            while app.stack().sessions().count() < crate::app::MAX_SESSIONS {
                let (result, _) = app.agent_request(Some("a"), Request::Open { title: String::new() }, &host);
                assert!(result.is_ok(), "{result:?}");
            }
            let (result, _) = app.agent_request(Some("a"), Request::Open { title: String::new() }, &host);
            assert!(
                matches!(&result, Err(Error::Failed(text)) if text.contains("as many as programs may open")),
                "{result:?}"
            );
            assert_eq!(app.stack().sessions().count(), crate::app::MAX_SESSIONS);
        }

        #[test]
        fn the_first_request_asks_the_user_and_others_wait() {
            let mut app = app_with(&[("AllowAgentReading", "true")]);
            let host = running(false, true);
            let (result, effects) = app.agent_request(Some("a"), Request::Terminals, &host);
            assert_eq!(
                (result, effects),
                (Err(Error::Waiting), vec![Effect::AskAgent("a".into())])
            );
            assert_eq!(
                app.agent_request(Some("b"), Request::Terminals, &host),
                (Err(Error::Waiting), vec![])
            );
            let question = |ancestors| {
                app.agent_question(
                    "a",
                    Asker {
                        name: Some("claude"),
                        ancestors,
                        ..Asker::default()
                    },
                    &host,
                )
                .unwrap()
            };
            assert!(question(&[]).contains("claude"));
            assert!(question(&[7, SHELL, 1]).contains("It was started in the tab"));
            assert!(question(&[7, 1]).contains("It was not started in a terminal of Kudari."));
            assert!(!question(&[]).contains("It was"));
            assert_eq!(app.agent_question("b", Asker::default(), &host), None);
            assert_eq!(app.agent_answered("a", true), [Effect::AgentAccess(true)]);
            assert!(ask(&mut app, Request::Terminals, &host).is_ok());
            assert_eq!(app.agent_answered("a", false), []);
            let (result, _) = app.agent_request(None, Request::Terminals, &host);
            assert_eq!(result, Err(Error::Denied(DENIED.into())));
            assert_eq!(Error::Waiting.message(), WAITING);
        }

        #[test]
        fn the_list_shows_sessions_and_terminals() {
            let mut app = allowed();
            let list: Value =
                serde_json::from_str(&ask(&mut app, Request::Terminals, &running(true, false)).unwrap()).unwrap();
            let terminal = &list["sessions"][0]["terminals"][0];
            assert_eq!(list["sessions"][0]["active"], true);
            assert_eq!(list["sessions"][0]["opened_by_agent"], false);
            assert_eq!(terminal["process"], "zsh");
            assert_eq!(terminal["busy"], true);
            assert_eq!(terminal["columns"], 80);
            assert_eq!(terminal["keyboard_input"], true);
            assert!(terminal["title"].as_str().unwrap().starts_with("title"));
        }

        #[test]
        fn reading_names_a_terminal_that_runs() {
            let mut app = allowed();
            let host = running(false, true);
            assert_eq!(
                ask(&mut app, Request::Read { terminal: -1, lines: 3 }, &host),
                Ok("3 lines".into())
            );
            let many = ask(
                &mut app,
                Request::Read {
                    terminal: 0,
                    lines: u32::MAX,
                },
                &host,
            );
            assert_eq!(many, Ok(format!("{MAX_LINES} lines")));
            assert!(matches!(
                ask(&mut app, Request::Read { terminal: 9, lines: 0 }, &host),
                Err(Error::Invalid(_))
            ));
            let (second, _) = app.split(0, Some(crate::sessions::Orientation::Horizontal), &host);
            let second = second.unwrap();
            assert!(matches!(
                ask(
                    &mut app,
                    Request::Read {
                        terminal: second,
                        lines: 0
                    },
                    &host
                ),
                Err(Error::Failed(_))
            ));
        }

        #[test]
        fn typing_follows_the_rules_of_the_prompt() {
            let mut app = allowed();
            let host = running(false, true);
            let typed = ask(
                &mut app,
                Request::Type {
                    terminal: 0,
                    text: "ls".into(),
                    execute: true,
                },
                &host,
            );
            assert!(typed.unwrap().starts_with("Typed the command."));
            assert_eq!(*host.0.written.lock().unwrap(), b"\x1b[200~ls\x1b[201~");
            let empty = ask(
                &mut app,
                Request::Type {
                    terminal: 0,
                    text: String::new(),
                    execute: false,
                },
                &host,
            );
            assert!(matches!(empty, Err(Error::Invalid(_))));
            let busy = running(true, true);
            let refused = ask(
                &mut app,
                Request::Type {
                    terminal: 0,
                    text: "ls".into(),
                    execute: false,
                },
                &busy,
            );
            assert_eq!(refused, Err(Error::Denied(BUSY.into())));
            assert!(busy.0.written.lock().unwrap().is_empty());
        }

        #[test]
        fn marks_of_the_prompt_let_agents_type_without_a_paste() {
            let mut app = allowed();
            let host = Running(Arc::new(Shell {
                marked: true,
                ..Shell::default()
            }));
            let typed = ask(
                &mut app,
                Request::Type {
                    terminal: 0,
                    text: "dir".into(),
                    execute: true,
                },
                &host,
            );
            assert!(typed.unwrap().starts_with("Typed the command."));
            assert_eq!(*host.0.written.lock().unwrap(), b"dir");
            let unmarked = running(false, false);
            let refused = ask(
                &mut app,
                Request::Type {
                    terminal: 0,
                    text: "dir".into(),
                    execute: false,
                },
                &unmarked,
            );
            assert_eq!(refused, Err(Error::Denied(NOT_EDITING.into())));
        }

        #[test]
        fn keys_follow_the_same_rules() {
            let mut app = allowed();
            let host = running(true, false);
            assert_eq!(
                ask(
                    &mut app,
                    Request::Key {
                        terminal: 0,
                        key: "ctrl+c".into()
                    },
                    &host
                ),
                Ok(String::new())
            );
            assert_eq!(*host.0.written.lock().unwrap(), [0x03]);
            let refused = ask(
                &mut app,
                Request::Key {
                    terminal: 0,
                    key: "up".into(),
                },
                &host,
            );
            assert_eq!(refused, Err(Error::Denied(BUSY.into())));
        }

        #[test]
        fn terminals_come_in_the_order_of_the_tabs() {
            let mut app = allowed();
            let host = running(false, true);
            let first = app.stack().active_id().unwrap();
            let _ = app.add_session(SessionType::Single, &host);
            let (third, _) = app.add_session(SessionType::Single, &host);
            // The user moves the third tab to the front.
            app.stack_mut().move_tab_left(third);
            app.stack_mut().move_tab_left(third);
            let listed: Value = serde_json::from_str(&ask(&mut app, Request::Terminals, &host).unwrap()).unwrap();
            let order: Vec<i64> = listed["sessions"]
                .as_array()
                .unwrap()
                .iter()
                .map(|session| session["id"].as_i64().unwrap())
                .collect();
            let tabs: Vec<i64> = app.stack().tabs().iter().map(|id| i64::from(*id)).collect();
            assert_eq!(order, tabs);
            assert_eq!(order[0], i64::from(third));
            assert_eq!(order[1], i64::from(first));
        }

        #[test]
        fn agents_close_only_their_own_sessions() {
            let mut app = allowed();
            let host = running(false, true);
            let opened = ask(&mut app, Request::Open { title: "build".into() }, &host).unwrap();
            let opened: Value = serde_json::from_str(&opened).unwrap();
            let session = i32::try_from(opened["session"].as_i64().unwrap()).unwrap();
            assert!(app.is_agent_session(session));
            assert_eq!(app.stack().tab_title(session), Some("build"));
            assert_eq!(
                opened["terminal"],
                app.stack().session(session).unwrap().active_terminal
            );
            let long = ask(
                &mut app,
                Request::Open {
                    title: "x".repeat(MAX_TITLE + 1),
                },
                &host,
            );
            assert!(matches!(long, Err(Error::Invalid(_))));
            let turned = ask(
                &mut app,
                Request::Open {
                    title: "photo\u{202e}gpj.exe".into(),
                },
                &host,
            );
            assert!(matches!(turned, Err(Error::Invalid(_))), "{turned:?}");
            assert!(matches!(
                ask(&mut app, Request::Close { session: 0 }, &host),
                Err(Error::Denied(_))
            ));
            let _ = app.agent_request(Some("b"), Request::Terminals, &host);
            let _ = app.agent_answered("b", true);
            let (other, _) = app.agent_request(Some("b"), Request::Close { session }, &host);
            assert!(matches!(other, Err(Error::Denied(_))), "another agent: {other:?}");
            assert!(app.stack().session(session).is_some());
            // A session the user protected stays, and the agent learns why.
            app.stack_mut().session_mut(session).unwrap().closable = false;
            let (protected, effects) = app.agent_request(Some("a"), Request::Close { session }, &host);
            assert!(matches!(protected, Err(Error::Denied(_))), "{protected:?}");
            assert!(
                !effects.iter().any(|effect| matches!(effect, Effect::Ask { .. })),
                "{effects:?}"
            );
            app.stack_mut().session_mut(session).unwrap().closable = true;
            assert_eq!(ask(&mut app, Request::Close { session }, &host), Ok(String::new()));
            assert!(app.stack().session(session).is_none());
        }

        #[test]
        fn a_session_of_an_agent_opens_behind_the_tab_of_the_user() {
            // The user types in the active tab, a password perhaps.
            let mut app = allowed();
            let _ = app.set_geometry(800, 400, 8.0, 16.0);
            let host = running(false, true);
            let user = app.stack().active_id();
            let (opened, effects) = app.agent_request(Some("a"), Request::Open { title: "build".into() }, &host);
            let opened: Value = serde_json::from_str(&opened.unwrap()).unwrap();
            let session = i32::try_from(opened["session"].as_i64().unwrap()).unwrap();
            assert_eq!(app.stack().active_id(), user, "the agent took the tab of the user");
            assert!(
                !effects.iter().any(|effect| matches!(effect, Effect::Focus(_))),
                "the agent took the keyboard: {effects:?}"
            );
            // Its terminal starts all the same, so that the agent can use it.
            let terminal = app.stack().session(session).unwrap().active_terminal;
            assert!(app.pending_starts().iter().any(|start| start.terminal == terminal));
            assert_eq!(opened["terminal"], terminal);
        }

        #[test]
        fn only_the_end_of_an_agent_counts() {
            let mut app = allowed();
            // Other programs come and go on the bus all the time.
            assert!(app.agent_gone(":1.99").is_empty(), "never an agent");
            assert_eq!(app.agent_gone("a"), [Effect::AgentAccess(false)]);
            assert!(app.agent_gone("a").is_empty(), "gone already");
        }

        #[test]
        fn access_ends_with_the_agent_or_the_user() {
            let mut app = allowed();
            let host = running(false, true);
            assert_eq!(app.revoke_agents(), [Effect::AgentAccess(false)]);
            assert_eq!(
                ask(&mut app, Request::Terminals, &host),
                Err(Error::Denied(DENIED.into()))
            );
            assert_eq!(app.agent_gone("a"), [Effect::AgentAccess(false)]);
            let (_, effects) = app.agent_request(Some("a"), Request::Terminals, &host);
            assert_eq!(effects, [Effect::AskAgent("a".into())]);
            assert_eq!(
                app.agent_gone("a"),
                [Effect::CloseAgentQuestion, Effect::AgentAccess(false)]
            );
            let _ = app.agent_request(Some("b"), Request::Terminals, &host);
            assert_eq!(
                app.forget_agents(),
                [Effect::CloseAgentQuestion, Effect::AgentAccess(false)]
            );
            assert_eq!(app.forget_agents(), [Effect::AgentAccess(false)]);
        }
    }
}
