// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! The interface of Kudari for Windows for agents and scripts: what comes over the named pipe goes to the controller
//! on the Qt thread. The rest is in [`kudari_core::callers`].

use std::sync::{Arc, LazyLock};

use kudari_core::agent::Request;
use kudari_core::callers::{Agents, Answer, Window};
use kudari_core::handoff::Promise;
use kudari_core::scripted;
use kudari_qt::controller::{Scripting, queue};

struct Qt;

impl scripted::Window for Qt {
    fn call(&self, call: scripted::Call) {
        queue(move |controller| call(&mut Scripting(controller)));
    }
}

impl Window for Qt {
    fn request(&self, agent: String, request: Request, promise: Promise<Answer>) {
        queue(move |controller| promise.keep(|| controller.agent_request(Some(&agent), request)));
    }

    fn gone(&self, agent: String) {
        queue(move |controller| controller.agent_gone(&agent));
    }
}

static AGENTS: LazyLock<Arc<Agents<Qt>>> = LazyLock::new(|| Agents::new(Qt));

/// Listens for agents and scripts.
pub fn listen() {
    AGENTS.listen();
}

/// Asks the user whether `agent` may use Kudari, with the name of its program.
pub fn ask_user(agent: String) {
    AGENTS.find(agent, |agent, caller| {
        queue(move |mut controller| {
            // The question is part of the window, which shows for it.
            if controller.as_mut().ask_about_agent(&agent, caller.asker()) && !*controller.window_visible() {
                controller.toggle_window();
            }
        });
    });
}

/// Withdraws the question about an agent that went.
pub fn close_question() {
    queue(kudari_qt::controller::qobject::Controller::agent_question_closed);
}

/// `kudari mcp`, for the Kudari of this user.
pub fn run_mcp() -> i32 {
    // In English, as everything an agent hears.
    kudari_core::callers::run_mcp("Kudari is not running. The user can start it from the Start menu.")
}
