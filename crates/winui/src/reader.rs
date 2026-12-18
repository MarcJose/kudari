// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! Tells screen readers what the terminal with the keyboard shows, and where its cursor is. It
//! costs nothing until one asks.

use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, PoisonError};

use accesskit::{
    ActionHandler, ActionRequest, ActivationHandler, Node, NodeId, Role, TextPosition, TextSelection, TreeId, TreeInfo,
    TreeUpdate,
};
use accesskit_windows::{Adapter, HWND, LPARAM, WPARAM};

use crate::system::Handle;

const TERMINAL: NodeId = NodeId(0);

thread_local! {
    static ADAPTER: RefCell<Option<Adapter>> = const { RefCell::new(None) };
}

/// The text and the offset of the cursor in UTF-16.
pub type Screen = (String, Option<usize>);

/// Whether a screen reader ever asked, and the screen it should get next.
static ASKED: AtomicBool = AtomicBool::new(false);
static SCREEN: Mutex<Screen> = Mutex::new((String::new(), None));

struct Asked<F>(F);

impl<F: FnMut()> ActivationHandler for Asked<F> {
    /// The terminals live on another thread, so the screen comes a moment later.
    fn request_initial_tree(&mut self) -> Option<TreeUpdate> {
        ASKED.store(true, Ordering::Relaxed);
        (self.0)();
        None
    }
}

/// Screen readers read the terminal; they type with the keyboard.
struct Nothing;

impl ActionHandler for Nothing {
    fn do_action(&mut self, _: ActionRequest) {}
}

pub fn attach(window: Handle) {
    let adapter = Adapter::new(HWND(window.0 as *mut _), false, Nothing);
    ADAPTER.set(Some(adapter));
}

/// Answers `WM_GETOBJECT`, and calls `ask` the first time.
pub fn answer(wide: usize, long: isize, ask: impl FnMut()) -> Option<isize> {
    let answer = ADAPTER.with_borrow_mut(|adapter| {
        let adapter = adapter.as_mut()?;
        adapter.handle_wm_getobject(WPARAM(wide), LPARAM(long), &mut Asked(ask))
    });
    // This talks to the screen reader, so the adapter is free again by now.
    answer.map(|answer| {
        let result: accesskit_windows::LRESULT = answer.into();
        result.0
    })
}

/// Whether someone wants to know about changes.
pub fn asked() -> bool {
    ASKED.load(Ordering::Relaxed)
}

/// Keeps the screen for the next `refresh`, from any thread.
pub fn keep(screen: Screen) {
    *SCREEN.lock().unwrap_or_else(PoisonError::into_inner) = screen;
}

/// Tells the screen reader about the screen that was kept.
pub fn refresh() {
    let events = ADAPTER.with_borrow_mut(|adapter| {
        adapter
            .as_mut()?
            .update_if_active(|| tree(SCREEN.lock().unwrap_or_else(PoisonError::into_inner).clone()))
    });
    if let Some(events) = events {
        events.raise();
    }
}

pub fn focus(focused: bool) {
    let events = ADAPTER.with_borrow_mut(|adapter| adapter.as_mut()?.update_window_focus_state(focused));
    if let Some(events) = events {
        events.raise();
    }
}

/// The terminal with a run of text for each line.
fn tree((text, cursor): Screen) -> TreeUpdate {
    let mut terminal = Node::new(Role::Terminal);
    terminal.set_label("Terminal");
    let mut nodes = Vec::new();
    let mut place = None;
    let mut offset = 0;
    for (number, line) in text.split_inclusive('\n').enumerate() {
        let id = NodeId(number as u64 + 1);
        let mut run = Node::new(Role::TextRun);
        let mut words = Vec::new();
        let mut lengths = Vec::new();
        let mut space = true;
        for (index, character) in line.chars().enumerate() {
            if cursor == Some(offset) {
                place = Some((id, index));
            }
            offset += character.len_utf16();
            lengths.push(character.len_utf8() as u8);
            if space && !character.is_whitespace() {
                // The library counts up to here only; the rest of a longer line is one word.
                words.extend(u8::try_from(index));
            }
            space = character.is_whitespace();
        }
        if cursor == Some(offset) && !line.ends_with('\n') {
            place = Some((id, lengths.len()));
        }
        run.set_value(line);
        run.set_character_lengths(lengths);
        run.set_word_starts(words);
        terminal.push_child(id);
        nodes.push((id, run));
    }
    if let Some((node, character_index)) = place {
        let position = TextPosition { node, character_index };
        terminal.set_text_selection(TextSelection {
            anchor: position,
            focus: position,
        });
    }
    nodes.push((TERMINAL, terminal));
    TreeUpdate {
        nodes,
        tree: Some(TreeInfo::new(TERMINAL)),
        tree_id: TreeId::ROOT,
        focus: TERMINAL,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_words_of_a_long_line_stay_in_their_order() {
        let update = tree(("ab ".repeat(200), Some(599)));
        let (_, run) = update.nodes.first().unwrap();
        let words = run.word_starts();
        assert_eq!(words.get(..3), Some([0, 3, 6].as_slice()));
        assert!(words.is_sorted() && words.last() == Some(&255), "{words:?}");
        assert_eq!(run.character_lengths().len(), 600);
        let (_, terminal) = update.nodes.last().unwrap();
        assert_eq!(terminal.text_selection().unwrap().focus.character_index, 599);
    }
}
