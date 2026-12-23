// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! AI agents on KDE Plasma: what they ask for comes over the D-Bus interface that all desktops on
//! Linux share, and goes to the Qt thread.

use std::pin::Pin;
use std::sync::{Arc, LazyLock};

use kudari_core::agent::Request;
use kudari_freedesktop::agents::{Agents, Answer, Caller, Window};
use kudari_freedesktop::reply::Promise;

use crate::controller::{qobject::Controller, queue};
use crate::kde::{self, qs, tr};

pub struct QtThread;

impl Window for QtThread {
    fn request(&self, agent: Option<String>, request: Request, promise: Promise<Answer>) {
        queue(move |c| promise.keep(|| c.agent_request(agent.as_deref(), request)));
    }

    fn gone(&self, agent: String) {
        queue(move |c| c.agent_gone(&agent));
    }
}

pub static AGENTS: LazyLock<Arc<Agents<QtThread>>> = LazyLock::new(|| Agents::new(QtThread));

/// Asks the user whether `agent` may use Kudari, with the name of its program.
pub fn ask_user(agent: String) {
    AGENTS.find(agent, |agent, caller| {
        queue(move |c| show_question(&c, &agent, &caller));
    });
}

fn show_question(c: &Pin<&mut Controller>, agent: &str, caller: &Caller) {
    let Some(text) = c.agent_question(agent, caller.asker()) else {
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
