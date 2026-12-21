// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! The `io.github.marcjose.kudari.Agent` D-Bus interface, which `kudari mcp` offers AI agents over
//! the Model Context Protocol. What they may do is decided in [`kudari_core::agent`]; this passes
//! their requests on.
//!
//! Any program of the user can call the interface, so the settings are not enough: Kudari also asks
//! the user before each new agent gets access. An agent is one D-Bus connection, named by its unique
//! name. On Wayland, other programs cannot click the answer for the user.

use std::collections::{BTreeSet, VecDeque};
use std::os::fd::OwnedFd;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use futures_util::StreamExt;
use kudari_core::agent::{self, Asker, Request};
use kudari_core::process;
use zbus::fdo::{DBusProxy, Error, RequestNameFlags, Result};
use zbus::message::Header;
use zbus::{Connection, block_on, interface};

use crate::Program;
use crate::reply::{Promise, ask};
use crate::scripts;

/// Where the interface is on the bus.
pub const PATH: &str = "/kudari/agent";

/// What an agent hears: the result, or why there is none.
pub type Answer = std::result::Result<String, agent::Error>;

/// The thread of the window, which gets what the agents ask for. Both queue it there and return.
pub trait Window: Send + Sync + 'static {
    /// The connection `agent` asks for something.
    fn request(&self, agent: Option<String>, request: Request, promise: Promise<Answer>);
    /// The connection `agent` ended, after one or more requests.
    fn gone(&self, agent: String);
}

/// The error of D-Bus that `kudari mcp` understands for an error of the core.
fn to_dbus(error: agent::Error) -> Error {
    let message = error.message().to_string();
    match error {
        agent::Error::Denied(_) => Error::AccessDenied(message),
        agent::Error::Waiting => Error::InteractiveAuthorizationRequired(message),
        agent::Error::Invalid(_) => Error::InvalidArgs(message),
        agent::Error::Failed(_) => Error::Failed(message),
        agent::Error::Busy => Error::TimedOut(message),
    }
}

/// The connections of the bus that asked as agents, and the last that left it. The method
/// calls of an agent and the signal that it left come on different threads, either first:
/// under the lock of them, a request is queued for the thread of the window before the
/// departure of its agent, or it finds the agent gone.
#[derive(Debug, Default)]
struct Connections {
    agents: BTreeSet<String>,
    /// Unique names are never given again, so a name found here left for good.
    gone: VecDeque<String>,
}

/// How many names of connections that left are kept: more than leave between a call and
/// the handling of it.
const GONE_KEPT: usize = 64;

impl Connections {
    /// Notes `name` as an agent; `false` where it already left.
    fn request(&mut self, name: &str) -> bool {
        if self.gone.iter().any(|gone| gone == name) {
            return false;
        }
        self.agents.insert(name.to_string());
        true
    }

    /// Notes that `name` left the bus; `true` where it was an agent.
    fn left(&mut self, name: String) -> bool {
        let agent = self.agents.remove(&name);
        if self.gone.len() == GONE_KEPT {
            self.gone.pop_front();
        }
        self.gone.push_back(name);
        agent
    }
}

/// The agents on one connection to the bus.
pub struct Agents<W> {
    window: W,
    callers: Mutex<Connections>,
    bus: OnceLock<Connection>,
}

impl<W: Window> Agents<W> {
    #[must_use]
    pub fn new(window: W) -> Arc<Self> {
        Arc::new(Self {
            window,
            callers: Mutex::default(),
            bus: OnceLock::new(),
        })
    }

    /// What to serve at [`PATH`].
    #[must_use]
    pub fn interface(self: &Arc<Self>) -> Interface<W> {
        Interface(Arc::clone(self))
    }

    /// Follows the connections that leave the bus, so that the access of an agent ends with its own.
    pub fn watch(self: &Arc<Self>, connection: Connection) {
        self.start(|agents| async move { agents.follow(connection).await });
    }

    /// Serves the interface on a connection of its own, with a name that [`crate::mcp::run`] finds,
    /// and the one for scripts beside it: for toolkits that keep theirs to themselves.
    pub fn serve(self: &Arc<Self>, program: &Program)
    where
        W: scripts::Window + Clone,
    {
        let (bus, name) = (program.bus(), name(program.id));
        self.start(|agents| async move {
            let bus = bus.serve_at(PATH, agents.interface()).name(name);
            let connection = scripts::on(bus, agents.window.clone()).build().await?;
            // Scripts know Kudari by one name on all desktops. Whoever has it already keeps it.
            let shared = connection.request_name_with_flags(scripts::SERVICE, RequestNameFlags::DO_NOT_QUEUE);
            if let Err(error) = shared.await {
                eprintln!("kudari: scripts do not reach this window: {error}");
            }
            agents.follow(connection).await
        });
    }

    fn start<F: Future<Output = zbus::Result<()>>>(
        self: &Arc<Self>,
        run: impl FnOnce(Arc<Self>) -> F + Send + 'static,
    ) {
        let agents = Arc::clone(self);
        let started = std::thread::Builder::new()
            .name("kudari-agents".to_owned())
            .spawn(move || {
                if let Err(error) = block_on(run(agents)) {
                    eprintln!("kudari: no access for AI agents: {error}");
                }
            });
        if let Err(error) = started {
            eprintln!("kudari: no thread for AI agents: {error}");
        }
    }

    async fn follow(&self, connection: Connection) -> zbus::Result<()> {
        let bus = DBusProxy::new(&connection).await?;
        let _ = self.bus.set(connection);
        // Only connections that end, with no new owner: the bus then leaves out the ones that
        // begin, half of the traffic.
        let mut changes = bus.receive_name_owner_changed_with_args(&[(2, "")]).await?;
        while let Some(change) = changes.next().await {
            let Ok(arguments) = change.args() else {
                continue;
            };
            let name = arguments.name().to_string();
            if name.starts_with(':') && arguments.new_owner().is_none() {
                self.left(name);
            }
        }
        Ok(())
    }

    /// A connection left the bus: the window hears of it where it was an agent, after the requests
    /// of that agent. Most connections that end never were agents, and the window sleeps on.
    fn left(&self, name: String) {
        let mut callers = self.callers.lock().unwrap_or_else(PoisonError::into_inner);
        if callers.left(name.clone()) {
            self.window.gone(name);
        }
    }

    /// Passes a request of the caller on to the core, on the thread of the window.
    async fn request(&self, header: &Header<'_>, request: Request) -> Result<String> {
        let caller = header.sender().map(ToString::to_string);
        let answer = {
            let mut callers = self.callers.lock().unwrap_or_else(PoisonError::into_inner);
            if caller.as_deref().is_some_and(|caller| !callers.request(caller)) {
                return Err(Error::Failed("The connection of the agent has ended.".to_string()));
            }
            ask(
                |promise| self.window.request(caller, request, promise),
                Err(agent::Error::Busy),
            )
        };
        answer.await.map_err(to_dbus)
    }

    /// Finds the program behind the connection `agent`, for the question to the user. That asks the
    /// bus, which must not happen on the thread of the window, so `found` gets it on another one.
    /// Without a thread, as when the user has as many processes as allowed, the question comes without
    /// the name of the program.
    pub fn find(self: &Arc<Self>, agent: String, found: impl Fn(String, Caller) + Send + Sync + 'static) {
        let (agents, found) = (Arc::clone(self), Arc::new(found));
        let (name, unnamed) = (agent.clone(), Arc::clone(&found));
        let started = std::thread::Builder::new().name("agent".to_owned()).spawn(move || {
            let caller = agents.bus.get().map(|bus| Caller::of(bus, &name));
            found(name, caller.unwrap_or_default());
        });
        if started.is_err() {
            unnamed(agent, Caller::default());
        }
    }
}

/// The name on the bus for a program that serves the interface by itself.
#[must_use]
pub fn name(program: &str) -> String {
    format!("{program}.Agent")
}

/// The program that asked as an agent.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Caller {
    pub program: Option<String>,
    pub path: Option<PathBuf>,
    /// The processes that it was started from.
    pub ancestors: Vec<u32>,
}

impl Caller {
    fn of(bus: &Connection, agent: &str) -> Self {
        let own = std::env::current_exe().ok();
        let Some((id, descriptor)) = process_of(bus, agent) else {
            return Self::default();
        };
        let caller = Self {
            program: process::program(id, own.as_deref()),
            path: process::program_path(id, own.as_deref()),
            ancestors: process::ancestors(id),
        };
        // Where the bus gave a descriptor of the process, it tells whether what was read under its id
        // is still of it, and not of a process that got the id since.
        if descriptor.is_some_and(|descriptor| !process::still_running(&descriptor)) {
            return Self::default();
        }
        caller
    }

    #[must_use]
    pub fn asker(&self) -> Asker<'_> {
        let path = self.path.as_deref();
        Asker {
            name: self.program.as_deref(),
            path,
            unusual: path.is_some_and(|path| agent::lies_in(path, &agent::unusual_folders())),
            ancestors: &self.ancestors,
        }
    }
}

/// The id of the process behind a connection to the bus, and a descriptor of the process where the
/// bus knows one (`ProcessFD`), which no other process can take over.
fn process_of(bus: &Connection, name: &str) -> Option<(u32, Option<OwnedFd>)> {
    block_on(async {
        let bus = DBusProxy::new(bus).await.ok()?;
        let name = zbus::names::BusName::try_from(name).ok()?;
        let credentials = bus.get_connection_credentials(name).await.ok()?;
        let id = credentials.process_id()?;
        Some((id, credentials.into_process_fd().map(OwnedFd::from)))
    })
}

/// The object on the bus.
pub struct Interface<W>(Arc<Agents<W>>);

/// The methods of [`Request`].
#[interface(name = "io.github.marcjose.kudari.Agent")]
impl<W: Window> Interface<W> {
    async fn terminals(&self, #[zbus(header)] header: Header<'_>) -> Result<String> {
        self.0.request(&header, Request::Terminals).await
    }

    #[zbus(name = "readTerminal")]
    async fn read_terminal(&self, #[zbus(header)] header: Header<'_>, terminal: i32, lines: u32) -> Result<String> {
        self.0.request(&header, Request::Read { terminal, lines }).await
    }

    /// Returns what happened, in words for the agent.
    #[zbus(name = "sendText")]
    async fn send_text(
        &self,
        #[zbus(header)] header: Header<'_>,
        terminal: i32,
        text: String,
        execute: bool,
    ) -> Result<String> {
        self.0
            .request(
                &header,
                Request::Type {
                    terminal,
                    text,
                    execute,
                },
            )
            .await
    }

    #[zbus(name = "sendKey")]
    async fn send_key(&self, #[zbus(header)] header: Header<'_>, terminal: i32, key: String) -> Result<()> {
        self.0.request(&header, Request::Key { terminal, key }).await.map(drop)
    }

    #[zbus(name = "openSession")]
    async fn open_session(&self, #[zbus(header)] header: Header<'_>, title: String) -> Result<String> {
        self.0.request(&header, Request::Open { title }).await
    }

    #[zbus(name = "closeSession")]
    async fn close_session(&self, #[zbus(header)] header: Header<'_>, session: i32) -> Result<()> {
        self.0.request(&header, Request::Close { session }).await.map(drop)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_agent_that_left_before_its_request_is_not_asked_about() {
        let mut connections = Connections::default();
        assert!(!connections.left(":1.7".to_string()), "it never asked");
        assert!(!connections.request(":1.7"));
        assert!(connections.agents.is_empty());
    }

    #[test]
    fn an_agent_that_leaves_after_its_request_is_told_of() {
        let mut connections = Connections::default();
        assert!(connections.request(":1.8"));
        assert!(connections.request(":1.8"), "a second request");
        assert!(connections.left(":1.8".to_string()));
        assert!(!connections.request(":1.8"), "gone for good");
        assert!(connections.agents.is_empty());
    }

    #[test]
    fn only_the_last_connections_that_left_are_kept() {
        let mut connections = Connections::default();
        for number in 0..GONE_KEPT + 10 {
            assert!(!connections.left(format!(":1.{number}")));
        }
        assert_eq!(connections.gone.len(), GONE_KEPT);
        assert!(!connections.request(&format!(":1.{}", GONE_KEPT + 9)));
        assert!(connections.request(":1.0"), "forgotten");
    }
}
