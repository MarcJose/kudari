// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! A second instance of Kudari and `kudari mcp` send requests as lines of JSON, and get
//! replies back the same way. Any line must be read without harm, and what was read must
//! come back the same after it is written again.

#![no_main]

use std::io::Cursor;

use kudari_core::remote::{Order, decode_order, decode_reply, encode_call, encode_reply, encode_request, read_line};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let mut reader = Cursor::new(data);
    while let Ok(Some(line)) = read_line(&mut reader, 4096) {
        if let Ok(order) = decode_order(&line) {
            let again = match &order {
                Order::Agent(request) => encode_request(request),
                Order::Script(method, words) => {
                    let _ = kudari_core::scripted::parse(method, words);
                    encode_call(method, words)
                }
            };
            assert_eq!(decode_order(&again), Ok(order));
        }
        if let Ok(reply) = decode_reply(&line) {
            assert_eq!(decode_reply(&encode_reply(&reply)), Ok(reply));
        }
    }
});
