// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! Answers from the thread of the window for calls that come over D-Bus.

use std::pin::Pin;
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::task::{Context, Poll, Waker};
use std::time::Duration;

use kudari_core::handoff::{Claim, handoff};

/// How long a call waits for the thread of the window. That thread can itself be waiting for a reply
/// on the same connection, so an unlimited wait could block both for good.
pub const TIMEOUT: Duration = Duration::from_secs(1);

/// What the thread of the window owes to a caller.
pub struct Promise<T> {
    claim: Claim,
    sender: Sender<T>,
}

impl<T> Promise<T> {
    /// Answers with what `action` gives, unless the caller gave up.
    pub fn keep(self, action: impl FnOnce() -> T) {
        if self.claim.start() {
            let _ = self.sender.send(action());
        }
    }
}

/// Queues a promise for the thread of the window and waits for its answer, or gives `fallback` when
/// that thread did not start on it within [`TIMEOUT`]. Then it never does, so a caller that hears of
/// a failure can try again without the first attempt happening as well.
///
/// The wait happens on a thread of its own. The thread of the connection stays free for other calls
/// and for the replies the thread of the window may be waiting for, such as the one of `KWin` with
/// the screen under the pointer; waiting there held up both for a second.
///
/// `queue` runs with the call, not with the first poll of the future, so that what the caller queues
/// after it runs after it.
pub fn ask<T: Send + 'static>(queue: impl FnOnce(Promise<T>), fallback: T) -> impl Future<Output = T> {
    let (handoff, claim) = handoff();
    let (sender, receiver) = channel();
    queue(Promise { claim, sender });
    async move {
        let reply = Reply::default();
        let answer = reply.clone();
        let waiting = std::thread::Builder::new()
            .name("kudari-ask".to_string())
            .spawn(move || answer.fill(handoff.wait(&receiver, TIMEOUT)));
        if waiting.is_err() {
            return fallback;
        }
        reply.await.unwrap_or(fallback)
    }
}

/// The answer that a thread hands to an `async` caller, once it is there.
struct Slot<T> {
    /// Whether the thread is done, with or without an answer.
    done: bool,
    answer: Option<T>,
    waker: Option<Waker>,
}

/// The answer that a thread hands to an `async` caller.
pub struct Reply<T>(Arc<Mutex<Slot<T>>>);

impl<T> Default for Reply<T> {
    fn default() -> Self {
        Self(Arc::new(Mutex::new(Slot {
            done: false,
            answer: None,
            waker: None,
        })))
    }
}

impl<T> Clone for Reply<T> {
    fn clone(&self) -> Self {
        Self(Arc::clone(&self.0))
    }
}

impl<T> Reply<T> {
    pub fn fill(&self, answer: Option<T>) {
        let mut slot = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        slot.done = true;
        slot.answer = answer;
        if let Some(waker) = slot.waker.take() {
            waker.wake();
        }
    }
}

impl<T> Future for Reply<T> {
    type Output = Option<T>;

    fn poll(self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Option<T>> {
        let mut slot = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if slot.done {
            return Poll::Ready(slot.answer.take());
        }
        slot.waker = Some(context.waker().clone());
        Poll::Pending
    }
}
