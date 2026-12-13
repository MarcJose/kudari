// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! Random input for parsers. Text from files, programs and the network reaches them, and a
//! panic would end at least a terminal. These run with every test; the coverage-guided
//! fuzzing of `fuzz/` goes much further, on nightly.

/// Characters that mean something to the parsers, so that random input gets past the
/// first checks instead of being rejected right away.
const ALPHABET: &[char] = &[
    '[', ']', '=', ':', ';', ',', '.', '/', '\\', '"', '\'', '%', '#', '@', '+', '-', '*', '~', '_', ' ', '\n', '\t',
    '0', '1', '9', 'a', 'f', 'x', 'E', 'e', 'k', 'y', 'ä', '€', '😀', '\u{0}', '\u{1b}', '\u{7f}', '\u{2500}',
];

/// Bytes that mean something to the scanner and to the readers of lines: escapes and their
/// terminators, the C1 controls, and the starts of UTF-8 sequences.
const BYTES: &[u8] = &[
    0x1b, 0x07, b'[', b']', b';', b'\\', b'0', b'1', b'3', b'7', b'9', b'A', b'B', b'C', b'D', b'\n', b'{', b'"', 0x00,
    0x9c, 0x9d, 0xc2, 0xe2, 0xf0, 0xff,
];

/// A small generator: the runs have to be repeatable, not unpredictable.
pub struct Random(u64);

impl Random {
    #[must_use]
    pub fn new(seed: u64) -> Self {
        Self(seed.wrapping_mul(2) + 1)
    }

    pub fn below(&mut self, limit: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % limit.max(1) as u64) as usize
    }

    /// A character of [`ALPHABET`].
    fn character(&mut self) -> char {
        ALPHABET.get(self.below(ALPHABET.len())).copied().unwrap_or('a')
    }

    fn text(&mut self, length: usize) -> String {
        (0..length).map(|_| self.character()).collect()
    }

    /// Any byte half of the time, else one of [`BYTES`].
    fn byte(&mut self) -> u8 {
        if self.below(2) == 0 {
            self.below(256) as u8
        } else {
            BYTES.get(self.below(BYTES.len())).copied().unwrap_or(0)
        }
    }

    fn bytes(&mut self, length: usize) -> Vec<u8> {
        (0..length).map(|_| self.byte()).collect()
    }

    /// `sample` with bytes replaced, removed or inserted.
    fn mutated_bytes(&mut self, sample: &[u8]) -> Vec<u8> {
        let mut bytes = sample.to_vec();
        for _ in 0..=self.below(8) {
            if bytes.is_empty() {
                break;
            }
            let index = self.below(bytes.len());
            let replacement = self.byte();
            match self.below(3) {
                0 => {
                    if let Some(byte) = bytes.get_mut(index) {
                        *byte = replacement;
                    }
                }
                1 => drop(bytes.remove(index)),
                _ => bytes.insert(index, replacement),
            }
        }
        bytes
    }

    /// `sample` with characters replaced, removed or inserted.
    fn mutated(&mut self, sample: &str) -> String {
        let mut characters: Vec<char> = sample.chars().collect();
        for _ in 0..=self.below(8) {
            if characters.is_empty() {
                break;
            }
            let index = self.below(characters.len());
            let replacement = self.character();
            match self.below(3) {
                0 => {
                    if let Some(character) = characters.get_mut(index) {
                        *character = replacement;
                    }
                }
                1 => drop(characters.remove(index)),
                _ => characters.insert(index, replacement),
            }
        }
        characters.into_iter().collect()
    }
}

/// Random strings of up to 80 characters and some of up to 4,000, followed by damaged
/// copies of `samples`.
#[must_use]
pub fn inputs(samples: &[&str]) -> Vec<String> {
    let mut random = Random::new(0x5eed);
    let mut inputs: Vec<String> = (0..2000)
        .map(|index| {
            let length = random.below(if index % 40 == 0 { 4000 } else { 80 });
            random.text(length)
        })
        .collect();
    for sample in samples {
        inputs.extend((0..1000).map(|_| random.mutated(sample)));
    }
    inputs
}

/// The same as [`inputs`] in bytes, for what reads output and sockets, which need not be
/// UTF-8.
#[must_use]
pub fn byte_inputs(samples: &[&[u8]]) -> Vec<Vec<u8>> {
    let mut random = Random::new(0xb17e);
    let mut inputs: Vec<Vec<u8>> = (0..2000)
        .map(|index| {
            let length = random.below(if index % 40 == 0 { 4000 } else { 80 });
            random.bytes(length)
        })
        .collect();
    for sample in samples {
        inputs.extend((0..1000).map(|_| random.mutated_bytes(sample)));
    }
    inputs
}
