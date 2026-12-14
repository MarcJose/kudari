// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! The memory of the history: when the width of a terminal changes, and while it fills. A test
//! binary of its own, so that its allocator counts only what these tests hold, one after the
//! other.

use std::alloc::{GlobalAlloc, Layout, System};
use std::fmt::Write as _;
use std::sync::atomic::{AtomicIsize, Ordering};

use alacritty_terminal::event::VoidListener;
use alacritty_terminal::term::cell::Cell;
use alacritty_terminal::term::test::TermSize;
use alacritty_terminal::term::{Config, Term};
use alacritty_terminal::vte::ansi::{Processor, StdSyncHandler};

/// The bytes allocated and not freed.
static HELD: AtomicIsize = AtomicIsize::new(0);

struct Counting;

// SAFETY: every call goes to the system allocator with the same arguments; only the bytes it
// hands out and takes back are counted.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        HELD.fetch_add(isize::try_from(layout.size()).unwrap_or(isize::MAX), Ordering::Relaxed);
        // SAFETY: as for `System`, with the caller's layout.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        HELD.fetch_sub(isize::try_from(layout.size()).unwrap_or(isize::MAX), Ordering::Relaxed);
        // SAFETY: as for `System`: `ptr` came from it with this layout.
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        HELD.fetch_add(
            isize::try_from(size).unwrap_or(isize::MAX) - isize::try_from(layout.size()).unwrap_or(isize::MAX),
            Ordering::Relaxed,
        );
        // SAFETY: as for `System`: `ptr` came from it with this layout.
        unsafe { System.realloc(ptr, layout, size) }
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

fn held() -> isize {
    HELD.load(Ordering::Relaxed)
}

/// One test at a time: the counter is of the whole process, and the tests run on threads side
/// by side, so that one would count what the other allocates or frees.
static ALONE: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// A terminal with a history of 20,000 full lines of 100 columns.
fn full_history() -> Term<VoidListener> {
    let config = Config {
        scrolling_history: 20_000,
        ..Config::default()
    };
    let mut term = Term::new(config, &TermSize::new(100, 24), VoidListener);
    let line = "x".repeat(99) + "\r\n";
    Processor::<StdSyncHandler>::new().advance(&mut term, line.repeat(20_100).as_bytes());
    term
}

/// A history grows by about the cells of the new columns when the terminal is three columns
/// wider, not by twice its size. `alacritty_terminal` 0.26 doubled the room of every line it
/// widened and kept it; fixed in `third_party`.
#[test]
fn three_columns_more_take_little_more_memory() {
    let _alone = ALONE.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut term = full_history();
    let before = held();
    term.resize(TermSize::new(103, 24));
    let after = held();
    let grown = (after - before) * 100 / before;
    assert!(
        grown < 10,
        "three columns more took {grown} % more memory: {before} bytes before, {after} after"
    );
}

/// A history gives the memory of a much wider terminal back when it is as narrow as before,
/// as after zooming out and in again.
#[test]
fn a_terminal_as_narrow_as_before_gives_the_memory_back() {
    let _alone = ALONE.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut term = full_history();
    let before = held();
    term.resize(TermSize::new(140, 24));
    term.resize(TermSize::new(100, 24));
    let after = held();
    let kept = (after - before) * 100 / before;
    assert!(
        kept < 5,
        "as narrow as before, the history kept {kept} % more memory: {before} bytes before, {after} after"
    );
}

/// The bytes that `printed` lines take in a new terminal of 315×93 cells with a history of
/// `history` lines, beyond those of the terminal before any output.
fn taken_by(printed: usize, history: usize) -> isize {
    let config = Config {
        scrolling_history: history,
        ..Config::default()
    };
    let mut lines = String::new();
    for number in 1..=printed {
        let _ = write!(lines, "{number}\r\n");
    }
    let mut term = Term::new(config, &TermSize::new(315, 93), VoidListener);
    let empty = held();
    Processor::<StdSyncHandler>::new().advance(&mut term, lines.as_bytes());
    held() - empty
}

/// The bytes of `rows` rows of 315 cells.
fn rows(rows: usize) -> isize {
    isize::try_from(rows * 315 * std::mem::size_of::<Cell>()).unwrap_or(isize::MAX)
}

/// A terminal whose history holds 100 lines takes no room for more. `alacritty_terminal` 0.26
/// added room for 1,000 lines at the first line that went into the history, and kept it;
/// fixed in `third_party`.
#[test]
fn a_short_history_takes_no_room_beyond_it() {
    let _alone = ALONE.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let taken = taken_by(300, 100);
    assert!(
        taken < rows(110),
        "a history of 100 lines took {taken} bytes, the room of {} rows",
        taken / rows(1)
    );
}

/// A terminal that has scrolled by a few lines takes room for about a screen more, not for
/// 1,000 lines, and a history for about its lines while it fills, and when it is full.
#[test]
fn a_history_takes_room_as_it_fills() {
    let _alone = ALONE.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let taken = taken_by(100, 10_000);
    assert!(
        taken < rows(2 * 93),
        "seven lines in the history took {taken} bytes, the room of {} rows",
        taken / rows(1)
    );
    let filling = taken_by(1_000, 10_000);
    assert!(
        filling < rows(1_000 + 2 * 93),
        "a history of 1,000 lines took {filling} bytes, the room of {} rows",
        filling / rows(1)
    );
    let full = taken_by(12_000, 10_000);
    assert!(
        full < rows(10_000 + 93),
        "a full history took {full} bytes, the room of {} rows",
        full / rows(1)
    );
}
