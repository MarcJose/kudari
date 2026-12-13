// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! The scanner of the marks reads every byte a program writes to its terminal, also over
//! `ssh` from another machine. Any bytes, cut anywhere into pieces as the PTY delivers
//! them, must give the same marks and the same bytes as in one piece.

#![no_main]

use std::sync::Mutex;

use kudari_core::marks::{Marks, Scanner};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    // The first byte: whether the shell signs its marks, and into how many pieces the rest
    // is cut; the next bytes say where.
    let Some((&head, rest)) = data.split_first() else {
        return;
    };
    let key = (head & 0x80 != 0).then_some("fuzz");
    let count = usize::from(head & 0x0f).min(rest.len());
    let (cuts, output) = rest.split_at(count);

    let whole_marks = Mutex::new(Marks::default());
    let mut whole = output.to_vec();
    Scanner::new(key).scan(&mut whole, &whole_marks, &|| true);

    let mut positions: Vec<usize> = cuts.iter().map(|&cut| usize::from(cut) * output.len() / 256).collect();
    positions.sort_unstable();
    let pieces_marks = Mutex::new(Marks::default());
    let mut scanner = Scanner::new(key);
    let mut pieces = Vec::with_capacity(output.len());
    let mut start = 0;
    for end in positions.into_iter().chain([output.len()]) {
        let mut piece = output[start..end].to_vec();
        scanner.scan(&mut piece, &pieces_marks, &|| true);
        pieces.extend_from_slice(&piece);
        start = end;
    }

    assert_eq!(pieces, whole, "the bytes depend on where the output was cut");
    assert_eq!(
        *pieces_marks.lock().unwrap(),
        *whole_marks.lock().unwrap(),
        "the marks depend on where the output was cut"
    );
});
