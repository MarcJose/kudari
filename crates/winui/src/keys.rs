// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! The keys of Windows as the core knows them.

use kudari_core::input::{Key, Modifiers};
use kudari_core::view::Physical;
use windows_reactor::InputModifiers;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{MAPVK_VK_TO_CHAR, MapVirtualKeyW, ToUnicode, VkKeyScanW};

use crate::input::Press;

/// The modifiers that come with the mouse.
pub fn modifiers(held: InputModifiers) -> Modifiers {
    [
        (InputModifiers::SHIFT, Modifiers::SHIFT),
        (InputModifiers::CONTROL, Modifiers::CONTROL),
        (InputModifiers::ALT, Modifiers::ALT),
        (InputModifiers::WINDOWS, Modifiers::META),
    ]
    .into_iter()
    .filter(|(theirs, _)| held.contains(*theirs))
    .fold(Modifiers::NONE, |all, (_, ours)| all | ours)
}

pub fn key(press: &Press) -> Key {
    match press.code {
        0x08 => Key::Backspace,
        0x09 => Key::Tab,
        0x0d if press.extended => Key::Enter,
        0x0d => Key::Return,
        0x1b => Key::Escape,
        0x21 => Key::PageUp,
        0x22 => Key::PageDown,
        0x23 => Key::End,
        0x24 => Key::Home,
        0x25 => Key::Left,
        0x26 => Key::Up,
        0x27 => Key::Right,
        0x28 => Key::Down,
        0x2d => Key::Insert,
        0x2e => Key::Delete,
        code @ 0x70..=0x87 => Key::Function((code - 0x6f) as u8),
        code => {
            // SAFETY: plain numbers. The high bit marks a dead key.
            let character = unsafe { MapVirtualKeyW(code, MAPVK_VK_TO_CHAR) } & 0x7fff_ffff;
            match char::from_u32(character) {
                Some(character) if character != '\0' => Key::Character(character),
                _ => Key::Other,
            }
        }
    }
}

/// What a key types with these modifiers, without disturbing a dead key that waits.
pub fn text(press: &Press, held: Modifiers) -> String {
    let mut state = [0u8; 256];
    for (modifier, code) in [
        (Modifiers::SHIFT, 0x10),
        (Modifiers::CONTROL, 0x11),
        (Modifiers::ALT, 0x12),
    ] {
        if held.contains(modifier)
            && let Some(key) = state.get_mut(code)
        {
            *key = 0x80;
        }
    }
    let mut buffer = [0u16; 8];
    // Bit 2 leaves the state of the keyboard alone.
    // SAFETY: the state has the 256 bytes Windows reads, and the buffer comes with its length.
    let length = unsafe {
        ToUnicode(
            press.code,
            press.scan,
            state.as_ptr(),
            buffer.as_mut_ptr(),
            buffer.len() as i32,
            1 << 2,
        )
    };
    let length = usize::try_from(length).unwrap_or(0);
    String::from_utf16_lossy(buffer.get(..length).unwrap_or_default())
}

/// The key apart from what it types: its digit in the row of digits, whose places on the keyboard
/// have the codes 2 to 10 in each layout, for 1 to 9, and its character without modifiers.
pub fn physical(press: &Press) -> Physical {
    let digit = match press.scan {
        place @ 2..=10 => Some(place as u8 - 1),
        _ => None,
    };
    let base = text(press, Modifiers::NONE).chars().next();
    Physical {
        digit: digit.filter(|_| !press.extended),
        base: base.filter(|character| !character.is_control()),
    }
}

/// The code of Windows for a key that it can listen to from anywhere.
pub fn code(key: Key) -> Option<u32> {
    Some(match key {
        Key::Function(number) => 0x6f + u32::from(number),
        Key::Return | Key::Enter => 0x0d,
        Key::Tab => 0x09,
        Key::Escape => 0x1b,
        Key::Insert => 0x2d,
        Key::Delete => 0x2e,
        Key::Home => 0x24,
        Key::End => 0x23,
        Key::PageUp => 0x21,
        Key::PageDown => 0x22,
        Key::Left => 0x25,
        Key::Up => 0x26,
        Key::Right => 0x27,
        Key::Down => 0x28,
        Key::Character(character) => {
            let character = character.to_lowercase().next().unwrap_or(character);
            // SAFETY: a plain number. The low byte is the key, the high one what is held.
            let found = unsafe { VkKeyScanW(u16::try_from(u32::from(character)).ok()?) };
            u32::from(u16::try_from(found).ok()? & 0xff)
        }
        _ => return None,
    })
}
