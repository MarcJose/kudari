// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! Orders from any thread for the one that talks to the desktop.

use std::collections::VecDeque;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::task::{Poll, Waker};

pub struct Queue<T>(Mutex<(VecDeque<T>, Option<Waker>)>);

impl<T> Default for Queue<T> {
    fn default() -> Self {
        Self(Mutex::new((VecDeque::new(), None)))
    }
}

impl<T> Queue<T> {
    fn lock(&self) -> MutexGuard<'_, (VecDeque<T>, Option<Waker>)> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn put(&self, order: T) {
        let waker = {
            let mut queue = self.lock();
            queue.0.push_back(order);
            queue.1.take()
        };
        if let Some(waker) = waker {
            waker.wake();
        }
    }

    /// Waits for the next one. Only one at a time may wait.
    pub async fn next(&self) -> T {
        std::future::poll_fn(|context| {
            let mut queue = self.lock();
            if let Some(order) = queue.0.pop_front() {
                return Poll::Ready(order);
            }
            queue.1 = Some(context.waker().clone());
            Poll::Pending
        })
        .await
    }
}
