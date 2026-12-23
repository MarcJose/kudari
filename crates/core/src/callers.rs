// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! The AI agents and the scripts of front ends without D-Bus: they come over [`crate::pipe`], and their
//! requests go to the thread of the window. What agents may do is decided in [`crate::agent`], and what
//! scripts can do is in [`crate::scripted`].
//!
//! Any program of the user can connect, so the settings are not enough: Kudari also asks the user
//! before each new agent gets access, and names the program that connected.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use crate::agent::{Caller, Error, Request};
use crate::handoff::{Promise, promise};
use crate::pipe::{self, Handler};
use crate::{remote, scripted};

/// How long a request waits for the thread of the window.
const TIMEOUT: Duration = Duration::from_secs(5);

/// What an agent hears: the result, or why there is none.
pub type Answer = Result<String, Error>;

/// The thread of the window, which gets what the agents ask for. Both queue it there and return.
pub trait Window: scripted::Window {
    /// The connection `agent` asks for something.
    fn request(&self, agent: String, request: Request, promise: Promise<Answer>);
    /// The connection `agent` ended.
    fn gone(&self, agent: String);
}

/// The agents that are connected.
pub struct Agents<W> {
    window: W,
    /// Their processes, for the question to the user.
    processes: Mutex<BTreeMap<String, u32>>,
}

impl<W: Window> Agents<W> {
    #[must_use]
    pub fn new(window: W) -> Arc<Self> {
        Arc::new(Self {
            window,
            processes: Mutex::default(),
        })
    }

    fn processes(&self) -> MutexGuard<'_, BTreeMap<String, u32>> {
        self.processes.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Listens for agents. Without that, they cannot reach Kudari, which works on.
    pub fn listen(self: &Arc<Self>) {
        let handler: Arc<dyn Handler> = Arc::<Self>::clone(self);
        if let Err(error) = pipe::address().and_then(|address| pipe::serve(&address, handler)) {
            eprintln!("kudari: agents cannot connect: {error}");
        }
    }

    /// Finds the program of the connection `agent`, for the question to the user. That reads the
    /// processes, which takes a moment, so `found` gets it on another thread. Without a thread, as
    /// when the user has as many processes as allowed, the question comes without its name.
    pub fn find(&self, agent: String, found: impl Fn(String, Caller) + Send + Sync + 'static) {
        let process = self.processes().get(&agent).copied();
        let found = Arc::new(found);
        let (name, unnamed) = (agent.clone(), Arc::clone(&found));
        let started = std::thread::Builder::new().name("agent".to_owned()).spawn(move || {
            found(name, process.map_or_default(Caller::of));
        });
        if started.is_err() {
            unnamed(agent, Caller::default());
        }
    }
}

impl<W: Window> Handler for Agents<W> {
    fn connected(&self, agent: &str, process: Option<u32>) {
        if let Some(process) = process {
            self.processes().insert(agent.to_owned(), process);
        }
    }

    fn request(&self, agent: &str, request: Request) -> Answer {
        // A request that timed out never runs later, so trying again cannot type twice.
        let (waiting, promise) = promise();
        self.window.request(agent.to_owned(), request, promise);
        waiting.wait(TIMEOUT).unwrap_or(Err(Error::Busy))
    }

    fn script(&self, method: &str, words: &[String]) -> Answer {
        let values = scripted::parse(method, words).map_err(Error::Invalid)?;
        let (waiting, promise) = promise();
        let method = method.to_owned();
        self.window
            .call(Box::new(move |window| promise.keep(|| window.call(&method, &values))));
        let late = || Err("Kudari did not answer in time.".to_owned());
        let value = waiting.wait(TIMEOUT).unwrap_or_else(late).map_err(Error::Failed)?;
        Ok(value.to_string())
    }

    fn gone(&self, agent: &str) {
        self.processes().remove(agent);
        self.window.gone(agent.to_owned());
    }
}

/// `kudari mcp`: the server of the Model Context Protocol on standard input and output, for the
/// Kudari of this user. An agent hears `not_running` while there is none.
#[must_use]
pub fn run_mcp(not_running: &str) -> i32 {
    let address = match pipe::address() {
        Ok(address) => address,
        Err(error) => {
            eprintln!("kudari mcp: {error}");
            return 1;
        }
    };
    let client = pipe::Client::new(address, not_running);
    crate::mcp::serve(&client, std::io::stdin().lock(), std::io::stdout().lock())
}

/// `kudari call METHOD ARGUMENTS`: calls a method of the Kudari of this user, as scripts on Linux do over
/// D-Bus, and prints what it gives. Returns the code to end with.
#[must_use]
pub fn run_script(words: &[String]) -> i32 {
    let usage = || {
        format!(
            "Usage: kudari call METHOD [ARGUMENT]...\n\nThe methods:\n{}",
            scripted::list()
        )
    };
    let Some((method, words)) = words.split_first() else {
        eprint!("{}", usage());
        return 2;
    };
    if matches!(method.as_str(), "-h" | "--help") {
        print!("{}", usage());
        return 0;
    }
    // A mistake shows as well while Kudari is not running.
    if let Err(wrong) = scripted::parse(method, words) {
        eprintln!("kudari call: {wrong}");
        return 2;
    }
    let stream = pipe::address().and_then(|address| pipe::connect(&address));
    let answer = match stream {
        Ok(stream) => remote::call(stream, method, words),
        Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => Err(error.to_string()),
        Err(_) => Err("Kudari is not running.".to_owned()),
    };
    match answer {
        Ok(answer) => {
            if !answer.is_empty() {
                println!("{answer}");
            }
            0
        }
        Err(refused) => {
            eprintln!("kudari call: {refused}");
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc::{Sender, channel};

    use super::*;

    /// A window that answers at once and tells who went.
    struct Quick(Mutex<Sender<String>>);

    impl scripted::Window for Quick {
        /// Without an app, it loses the call.
        fn call(&self, _: scripted::Call) {}
    }

    impl Window for Quick {
        fn request(&self, agent: String, request: Request, promise: Promise<Answer>) {
            promise.keep(|| Ok(format!("{agent}: {request:?}")));
        }

        fn gone(&self, agent: String) {
            self.0.lock().unwrap().send(agent).unwrap();
        }
    }

    #[test]
    fn a_request_reaches_the_window_and_so_does_the_end() {
        let (sender, gone) = channel();
        let agents = Agents::new(Quick(Mutex::new(sender)));
        agents.connected("a", Some(1));
        assert_eq!(agents.request("a", Request::Terminals), Ok("a: Terminals".to_owned()));
        Handler::gone(&*agents, "a");
        assert_eq!(gone.recv(), Ok("a".to_owned()));
        assert!(agents.processes().is_empty());
    }

    #[test]
    fn a_script_hears_why_it_did_nothing() {
        let agents = Agents::new(Quick(Mutex::new(channel().0)));
        let wrong = agents.script("dance", &[]);
        assert_eq!(wrong, Err(Error::Invalid("There is no method dance.".to_owned())));
        let lost = agents.script("addSession", &[]);
        assert_eq!(lost, Err(Error::Failed("Kudari did not answer in time.".to_owned())));
    }

    #[test]
    fn the_question_names_the_program_only_where_it_is_known() {
        let agents = Agents::new(Quick(Mutex::new(channel().0)));
        let (sender, found) = channel();
        let ask = |agent: &str| {
            let sender = sender.clone();
            agents.find(agent.to_owned(), move |agent, caller| {
                sender.send((agent, caller)).unwrap();
            });
            found.recv().unwrap()
        };
        agents.connected("a", Some(std::process::id()));
        let (agent, caller) = ask("a");
        assert_eq!(agent, "a");
        assert_eq!(caller.ancestors.first(), Some(&std::process::id()));
        assert_eq!(ask("b"), ("b".to_owned(), Caller::default()));
    }
}
