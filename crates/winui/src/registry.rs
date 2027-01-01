// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! The part of the registry that belongs to the user.

use windows_sys::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS};
use windows_sys::Win32::System::Registry::{
    HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_BINARY, RRF_RT_REG_SZ, RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW,
};

use crate::system::wide;

/// Whether there is a text of this name.
pub fn has_text(key: &str, name: &str) -> bool {
    let (key, name) = (wide(key), wide(name));
    // SAFETY: the texts end with a zero and outlive the call, which only looks for the value.
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            name.as_ptr(),
            RRF_RT_REG_SZ,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    };
    status == ERROR_SUCCESS
}

/// The first byte of a value with at most twelve.
pub fn first_byte(key: &str, name: &str) -> Option<u8> {
    let (key, name) = (wide(key), wide(name));
    let mut value = [0_u8; 12];
    let mut length = value.len() as u32;
    // SAFETY: the texts end with a zero, and the buffer is as long as it says.
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            name.as_ptr(),
            RRF_RT_REG_BINARY,
            std::ptr::null_mut(),
            value.as_mut_ptr().cast(),
            &raw mut length,
        )
    };
    let [first, ..] = value;
    (status == ERROR_SUCCESS && length > 0).then_some(first)
}

/// Writes a value of a kind such as [`REG_SZ`]. False if that failed.
pub fn write(key: &str, name: &str, kind: u32, value: &[u8]) -> bool {
    let (key, name) = (wide(key), wide(name));
    // SAFETY: the texts end with a zero, and the value is as long as it says.
    let status = unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            name.as_ptr(),
            kind,
            value.as_ptr().cast(),
            value.len() as u32,
        )
    };
    status == ERROR_SUCCESS
}

pub fn write_text(key: &str, name: &str, text: &str) -> bool {
    let bytes: Vec<u8> = wide(text).into_iter().flat_map(u16::to_ne_bytes).collect();
    write(key, name, REG_SZ, &bytes)
}

/// Takes a value away. False if it is still there.
pub fn delete(key: &str, name: &str) -> bool {
    let (key, name) = (wide(key), wide(name));
    // SAFETY: the texts end with a zero and outlive the call.
    let status = unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr()) };
    status == ERROR_SUCCESS || status == ERROR_FILE_NOT_FOUND
}
