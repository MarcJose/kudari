// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! The memory that the thread reading the PTY of a terminal holds. A test binary of its own,
//! so that the memory of the process grows by what its one test starts and nothing else.

#![cfg(target_os = "linux")]

use std::sync::Arc;
use std::time::Duration;

use alacritty_terminal::event::{VoidListener, WindowSize};
use alacritty_terminal::event_loop::{EventLoop, Msg};
use alacritty_terminal::sync::FairMutex;
use alacritty_terminal::term::test::TermSize;
use alacritty_terminal::term::{Config, Term};
use alacritty_terminal::tty::{self, Options as Pty, Shell};

/// The anonymous memory of the process that is in RAM, in KiB.
fn resident_anonymous() -> Option<usize> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    status
        .lines()
        .find_map(|line| line.strip_prefix("RssAnon:"))
        .and_then(|value| value.trim().trim_end_matches("kB").trim().parse().ok())
}

#[test]
fn a_terminal_that_reads_little_holds_a_small_buffer() {
    // Terminals whose program writes a line and then waits. The thread of each read its PTY
    // into a buffer of 1 MiB on its stack, zeroed and so in RAM until the terminal closed.
    const TERMINALS: usize = 8;
    let size = WindowSize {
        num_lines: 24,
        num_cols: 80,
        cell_width: 8,
        cell_height: 16,
    };
    let before = resident_anonymous().expect("RssAnon in the status of the process");
    let running: Vec<_> = (0..TERMINALS)
        .map(|_| {
            let term = Arc::new(FairMutex::new(Term::new(
                Config::default(),
                &TermSize::new(80, 24),
                VoidListener,
            )));
            let options = Pty {
                shell: Some(Shell::new(
                    "sh".to_string(),
                    vec!["-c".to_string(), "echo ready; sleep 30".to_string()],
                )),
                ..Pty::default()
            };
            let pty = tty::new(&options, size, 0).expect("a PTY");
            let event_loop = EventLoop::new(term, VoidListener, pty, false, false).expect("an event loop");
            let channel = event_loop.channel();
            (channel, event_loop.spawn())
        })
        .collect();
    // Every thread has read the line of its program.
    std::thread::sleep(Duration::from_secs(1));
    let grown = resident_anonymous()
        .expect("RssAnon in the status of the process")
        .saturating_sub(before);
    for (channel, thread) in running {
        let _ = channel.send(Msg::Shutdown);
        let _ = thread.join();
    }
    // With buffers of 64 KiB, the terminals and their threads take some 200 KiB each; with
    // those of 1 MiB they took more than 1 MiB each.
    assert!(
        grown < TERMINALS * 512,
        "{TERMINALS} terminals took {grown} KiB of memory"
    );
}
