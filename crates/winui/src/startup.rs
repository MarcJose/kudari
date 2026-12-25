// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! Starting with the session: the program is named under `Run` in the registry of the user, as the
//! list of startup apps of Windows knows it, too.

use crate::registry;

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
        // The first byte of the note is odd while the entry is off. Without a note, it is on.
        let approved = registry::first_byte(APPROVED, self.0).is_none_or(|first| first & 1 == 0);
        approved && registry::has_text(RUN, self.0)
    }

    /// Lets Windows start this program with the session, or no longer. False if that failed.
    pub fn set(&self, on: bool) -> bool {
        // A choice in Kudari counts over one in the list of startup apps.
        registry::delete(APPROVED, self.0);
        if !on {
            return registry::delete(RUN, self.0);
        }
        // In quotes, so that a path with spaces cannot start another program.
        std::env::current_exe()
            .is_ok_and(|program| registry::write_text(RUN, self.0, &format!("\"{}\"", program.display())))
    }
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
        let note =
            |first: u8| registry::write(APPROVED, entry.0, REG_BINARY, &[first, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        assert!(note(3) && !entry.is_on());
        assert!(note(2) && entry.is_on());
        // The choice in Kudari counts over it.
        assert!(note(3) && entry.set(true) && entry.is_on());
        assert!(entry.set(false) && !entry.is_on());
        assert!(entry.set(false), "nothing to take away is no failure");
    }
}
