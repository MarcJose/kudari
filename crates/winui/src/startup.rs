// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! Starting with the session: the program is named under `Run` in the registry of the user, as the
//! list of startup apps of Windows knows it, too.

use windows_sys::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS};
use windows_sys::Win32::System::Registry::{
    HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_BINARY, RRF_RT_REG_SZ, RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW,
};

use crate::system::wide;

const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
/// Where the list of startup apps notes what the user switched off there.
const APPROVED: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";

/// An entry by its name.
pub struct Entry(pub &'static str);

/// Apart from that of an installed Kudari, as its settings are.
pub const ENTRY: Entry = Entry("Kudari-WinUI");

impl Entry {
    /// Whether Windows starts the program with the session.
    pub fn is_on(&self) -> bool {
        self.is_named() && self.is_approved()
    }

    fn is_named(&self) -> bool {
        let (key, name) = (wide(RUN), wide(self.0));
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

    /// The first byte of the note is odd while the entry is off. Without a note, it is on.
    fn is_approved(&self) -> bool {
        let (key, name) = (wide(APPROVED), wide(self.0));
        let mut note = [0_u8; 12];
        let mut length = note.len() as u32;
        // SAFETY: the texts end with a zero, and the buffer is as long as it says.
        let status = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                key.as_ptr(),
                name.as_ptr(),
                RRF_RT_REG_BINARY,
                std::ptr::null_mut(),
                note.as_mut_ptr().cast(),
                &raw mut length,
            )
        };
        let [first, ..] = note;
        status != ERROR_SUCCESS || length == 0 || first & 1 == 0
    }

    /// Lets Windows start this program with the session, or no longer. False if that failed.
    pub fn set(&self, on: bool) -> bool {
        // A choice in Kudari counts over one in the list of startup apps.
        self.delete(APPROVED);
        if !on {
            return self.delete(RUN);
        }
        let Ok(program) = std::env::current_exe() else {
            return false;
        };
        // In quotes, so that a path with spaces cannot start another program.
        self.write(RUN, REG_SZ, &text(&format!("\"{}\"", program.display())))
    }

    fn write(&self, key: &str, kind: u32, value: &[u8]) -> bool {
        let (key, name) = (wide(key), wide(self.0));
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

    fn delete(&self, key: &str) -> bool {
        let (key, name) = (wide(key), wide(self.0));
        // SAFETY: the texts end with a zero and outlive the call.
        let status = unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr()) };
        status == ERROR_SUCCESS || status == ERROR_FILE_NOT_FOUND
    }
}

/// A text as the registry stores it.
fn text(value: &str) -> Vec<u8> {
    wide(value).into_iter().flat_map(u16::to_ne_bytes).collect()
}

#[cfg(test)]
mod tests {
    use windows_sys::Win32::System::Registry::REG_BINARY;

    use super::*;

    #[test]
    fn windows_starts_the_program_until_someone_switches_it_off() {
        let entry = Entry("Kudari-WinUI-Test");
        entry.set(false);
        assert!(!entry.is_on());
        assert!(entry.set(true) && entry.is_on());
        // As the list of startup apps switches it off, and on again.
        let note = |first: u8| entry.write(APPROVED, REG_BINARY, &[first, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        assert!(note(3) && !entry.is_on());
        assert!(note(2) && entry.is_on());
        // The choice in Kudari counts over it.
        assert!(note(3) && entry.set(true) && entry.is_on());
        assert!(entry.set(false) && !entry.is_on());
        assert!(entry.set(false), "nothing to take away is no failure");
    }
}
