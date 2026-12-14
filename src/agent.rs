// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! The `io.github.marcjose.kudari.Agent` D-Bus interface, which `kudari mcp` offers AI
//! agents over the Model Context Protocol. What they may do is decided in
//! [`kudari_core::agent`]; this passes their requests on.
//!
//! Any program of the user can call the interface, so the settings are not enough: Kudari
//! also asks the user before each new agent gets access. An agent is one D-Bus connection,
//! named by its unique name. On Wayland, other programs cannot click the answer for the user.

// `#[interface]` needs methods with `self`, but all state lives on the Qt thread.
#![allow(clippy::unused_self)]

use std::collections::{BTreeSet, VecDeque};
use std::path::Path;
use std::pin::Pin;
use std::sync::{Mutex, PoisonError};

use zbus::fdo::{Error, Result};
use zbus::interface;
use zbus::message::Header;

use crate::controller::{qobject::Controller, queue};
use crate::dbus::ask;
use crate::kde::{self, qs, tr};
use kudari_core::agent::{self, Request};

/// Asks the user whether `agent` may use Kudari, with the name of its program.
pub fn ask_user(agent: String) {
    // Finding the program asks the bus, which must not happen on the Qt thread. Without a
    // thread, as when the user has as many processes as allowed, the question comes without
    // the name of the program.
    let unnamed = agent.clone();
    let asked = std::thread::Builder::new().name("agent".to_string()).spawn(move || {
        let own = std::env::current_exe().ok();
        let (pid, process) = crate::dbus::process(&agent).unzip();
        let mut program = pid.and_then(|pid| crate::process::program(pid, own.as_deref()));
        let mut path = pid.and_then(|pid| crate::process::program_path(pid, own.as_deref()));
        let mut ancestors = pid.map_or_else(Vec::new, crate::process::ancestors);
        // Where the bus gave a descriptor of the process, it tells whether what was read
        // under its id is still of it, and not of a process that got the id since.
        if process
            .flatten()
            .is_some_and(|process| !crate::process::still_running(&process))
        {
            (program, path, ancestors) = (None, None, Vec::new());
        }
        queue(move |c| show_question(c, &agent, program.as_deref(), path.as_deref(), &ancestors));
    });
    if asked.is_err() {
        queue(move |c| show_question(c, &unnamed, None, None, &[]));
    }
}

fn show_question(c: Pin<&mut Controller>, agent: &str, program: Option<&str>, path: Option<&Path>, ancestors: &[u32]) {
    let Some(text) = c.agent_question(
        agent,
        agent::Asker {
            name: program,
            path,
            unusual: path.is_some_and(|path| agent::lies_in(path, &agent::unusual_folders())),
            ancestors,
        },
    ) else {
        return;
    };
    kde::rk_ask_agent(
        &qs(agent),
        &qs(&tr("@title:window", "AI Agent")),
        &qs(&text),
        &qs(&tr("@action:button", "Allow")),
        &qs(&tr("@action:button", "Deny")),
    );
}

/// The error of D-Bus that `kudari mcp` understands for an error of the core.
fn to_dbus(error: agent::Error) -> Error {
    let message = error.message().to_string();
    match error {
        agent::Error::Denied(_) => Error::AccessDenied(message),
        agent::Error::Waiting => Error::InteractiveAuthorizationRequired(message),
        agent::Error::Invalid(_) => Error::InvalidArgs(message),
        agent::Error::Failed(_) => Error::Failed(message),
    }
}

/// The connections of the bus that asked as agents, and the last that left it. The method
/// calls of an agent and the signal that it left come on different threads, either first:
/// under the lock of [`CONNECTIONS`], a request is queued for the Qt thread before the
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

static CONNECTIONS: Mutex<Connections> = Mutex::new(Connections {
    agents: BTreeSet::new(),
    gone: VecDeque::new(),
});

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

/// A connection left the bus: the Qt thread hears of it where it was an agent, after the
/// requests of that agent. Most connections that end never were agents, and the Qt thread
/// sleeps on.
pub fn left_bus(name: String) {
    let mut connections = CONNECTIONS.lock().unwrap_or_else(PoisonError::into_inner);
    let gone = name.clone();
    if connections.left(name) {
        queue(move |c| c.agent_gone(&gone));
    }
}

/// Passes a request of the caller on to the core, on the Qt thread.
async fn request(header: &Header<'_>, request: Request) -> Result<String> {
    let caller = header.sender().map(ToString::to_string);
    let answer = {
        let mut connections = CONNECTIONS.lock().unwrap_or_else(PoisonError::into_inner);
        if caller.as_deref().is_some_and(|caller| !connections.request(caller)) {
            return Err(Error::Failed("The connection of the agent has ended.".to_string()));
        }
        ask(
            move |c| c.agent_request(caller.as_deref(), request).map_err(to_dbus),
            Err(Error::Failed("Kudari did not answer in time.".to_string())),
        )
    };
    answer.await
}

pub struct Agent;

/// The methods of [`Request`].
#[interface(name = "io.github.marcjose.kudari.Agent")]
impl Agent {
    async fn terminals(&self, #[zbus(header)] header: Header<'_>) -> Result<String> {
        request(&header, Request::Terminals).await
    }

    #[zbus(name = "readTerminal")]
    async fn read_terminal(&self, #[zbus(header)] header: Header<'_>, terminal: i32, lines: u32) -> Result<String> {
        request(&header, Request::Read { terminal, lines }).await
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
        request(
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
        request(&header, Request::Key { terminal, key }).await.map(drop)
    }

    #[zbus(name = "openSession")]
    async fn open_session(&self, #[zbus(header)] header: Header<'_>, title: String) -> Result<String> {
        request(&header, Request::Open { title }).await
    }

    #[zbus(name = "closeSession")]
    async fn close_session(&self, #[zbus(header)] header: Header<'_>, session: i32) -> Result<()> {
        request(&header, Request::Close { session }).await.map(drop)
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
