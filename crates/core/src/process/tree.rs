// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! The programs of a terminal from a list of all processes, as Windows gives it: there is no
//! foreground process group, so the program in the foreground is the newest descendant of
//! the shell.

use std::path::Path;

/// The names of the console program beside `kudari.exe`: `kudari.com` in the archive, and
/// `kudari-console.exe` in the MSIX package and as Cargo builds it. It runs `kudari.exe mcp`
/// for an agent that starts `kudari mcp` through it.
const CONSOLE_PROGRAMS: [&str; 2] = ["kudari.com", "kudari-console.exe"];

/// Whether `image` is the console program beside `own`, the binary of Kudari. Windows
/// ignores case.
#[must_use]
pub fn is_console_program_of(image: &Path, own: &Path) -> bool {
    let named = image.file_name().and_then(|name| name.to_str()).is_some_and(|name| {
        CONSOLE_PROGRAMS
            .iter()
            .any(|console| name.eq_ignore_ascii_case(console))
    });
    let beside = match (image.parent(), own.parent()) {
        (Some(one), Some(other)) => one.as_os_str().eq_ignore_ascii_case(other.as_os_str()),
        _ => false,
    };
    named && beside
}

/// One entry of the list of processes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Process {
    pub id: u32,
    pub parent: u32,
    /// The filename of the program, such as `pwsh.exe`.
    pub name: String,
}

/// Processes that belong to the console rather than to the programs in it.
fn is_console(process: &Process) -> bool {
    ["conhost.exe", "OpenConsole.exe"]
        .iter()
        .any(|name| process.name.eq_ignore_ascii_case(name))
}

/// Whether `child` is a part of WSL that `parent`, a `wsl.exe`, started for itself. Windows does not
/// tell what runs in the Linux behind it.
fn is_part_of_wsl(parent: Option<&Process>, child: &Process) -> bool {
    parent.is_some_and(|parent| parent.name.eq_ignore_ascii_case("wsl.exe"))
        && ["wsl.exe", "wslhost.exe"]
            .iter()
            .any(|name| child.name.eq_ignore_ascii_case(name))
}

/// The program in the foreground: from the shell down, always to the newest child, which
/// comes last in the list, among those that `counts(parent, child)` takes for a child of
/// the terminal. The shell itself when it runs nothing.
///
/// Windows keeps the parent of a process after the parent ended, and gives its id to new
/// processes soon: an old process can name the shell as its parent. `counts` checks the
/// times they started.
#[must_use]
pub fn foreground(processes: &[Process], shell: u32, counts: impl Fn(u32, &Process) -> bool) -> u32 {
    let mut current = shell;
    // A list with reused process ids could form a loop; no chain is longer than the list.
    for _ in 0..processes.len() {
        let parent = processes.iter().find(|process| process.id == current);
        let child = processes.iter().rev().find(|process| {
            process.parent == current
                && process.id != current
                && !is_console(process)
                && !is_part_of_wsl(parent, process)
                && counts(current, process)
        });
        match child {
            Some(child) => current = child.id,
            None => break,
        }
    }
    current
}

/// The subsystem in the header of a program for Windows, from its first bytes: 2 for a
/// program with windows, 3 for one of the console. `None` for anything else.
#[must_use]
pub fn subsystem(header: &[u8]) -> Option<u16> {
    let bytes = |at: usize, count: usize| header.get(at..at.checked_add(count)?);
    if bytes(0, 2)? != b"MZ" {
        return None;
    }
    let pe = u32::from_le_bytes(bytes(0x3c, 4)?.try_into().ok()?) as usize;
    if bytes(pe, 4)? != b"PE\0\0" {
        return None;
    }
    // The optional header follows the signature and the file header of 20 bytes; its
    // subsystem is at the same place for 32 and 64 bits.
    let at = pe.checked_add(4 + 20 + 68)?;
    Some(u16::from_le_bytes(bytes(at, 2)?.try_into().ok()?))
}

/// The subsystem of programs with windows; see [`subsystem`].
pub const WINDOWS_SUBSYSTEM: u16 = 2;

/// The name of a program without `.exe`, as Linux shows it.
#[must_use]
pub fn name(processes: &[Process], id: u32) -> Option<String> {
    let process = processes.iter().find(|process| process.id == id)?;
    let name = &process.name;
    let stem = name
        .len()
        .checked_sub(4)
        .filter(|&end| {
            name.get(end..)
                .is_some_and(|extension| extension.eq_ignore_ascii_case(".exe"))
        })
        .and_then(|end| name.get(..end))
        .unwrap_or(name);
    Some(stem.to_string())
}

/// The most processes in a chain of parents: more are a loop, or not worth following.
pub const MOST_ANCESTORS: usize = 64;

/// Process `id` and its parents, as `parent` tells each, up to the first process or one seen
/// before.
#[must_use]
pub fn ancestors(id: u32, parent: impl Fn(u32) -> Option<u32>) -> Vec<u32> {
    let mut chain = vec![id];
    let mut id = id;
    while chain.len() < MOST_ANCESTORS {
        match parent(id) {
            Some(next) if next != 0 && !chain.contains(&next) => {
                chain.push(next);
                id = next;
            }
            _ => break,
        }
    }
    chain
}

/// The program behind process `id` for the question about an AI agent, without `.exe`; for
/// a process that `is_own` says is `kudari mcp`, the agent which started it.
#[must_use]
pub fn program(processes: &[Process], id: u32, is_own: impl Fn(u32) -> bool) -> Option<String> {
    name(processes, asker(processes, id, is_own)?).filter(|name| !name.is_empty())
}

/// The process behind process `id` for the question about an AI agent: for a process that
/// `is_own` says is `kudari mcp`, the agent which started it. An agent can start it through
/// the console program, which `is_own` counts as well, and whose parent is the agent.
#[must_use]
pub fn asker(processes: &[Process], id: u32, is_own: impl Fn(u32) -> bool) -> Option<u32> {
    let mut id = id;
    // A few steps: ids that Windows gave again can make a loop of parents.
    for _ in 0..4 {
        if !is_own(id) {
            return Some(id);
        }
        id = processes.iter().find(|process| process.id == id)?.parent;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_parents_go_up_to_the_first_process_and_stop_at_a_loop() {
        let parents = [(40, 30), (30, 1), (1, 0), (7, 8), (8, 7)];
        let parent = |id| {
            parents
                .iter()
                .find(|(child, _)| *child == id)
                .map(|(_, parent)| *parent)
        };
        assert_eq!(ancestors(40, parent), [40, 30, 1]);
        assert_eq!(ancestors(7, parent), [7, 8]);
        assert_eq!(ancestors(99, parent), [99]);
        assert_eq!(ancestors(1, |id| Some(id + 1)).len(), MOST_ANCESTORS);
    }

    fn process(id: u32, parent: u32, name: &str) -> Process {
        Process {
            id,
            parent,
            name: name.to_string(),
        }
    }

    fn list() -> Vec<Process> {
        vec![
            process(4, 0, "System"),
            process(10, 4, "kudari.exe"),
            process(11, 10, "pwsh.exe"),
            process(12, 10, "conhost.exe"),
            process(13, 11, "OpenConsole.exe"),
            process(14, 11, "git.exe"),
            process(15, 11, "ssh.EXE"),
            process(16, 15, "ssh-agent.exe"),
        ]
    }

    #[test]
    fn the_program_of_an_agent_is_the_parent_of_kudari_mcp() {
        assert_eq!(program(&list(), 14, |_| false).as_deref(), Some("git"));
        assert_eq!(program(&list(), 11, |id| id == 11).as_deref(), Some("kudari"));
        assert_eq!(program(&list(), 99, |_| false), None);
        assert_eq!(program(&list(), 99, |_| true), None);
    }

    #[test]
    fn an_agent_can_start_kudari_mcp_through_the_console_program() {
        // The agent 20 starts kudari.com 21 through the alias, which runs `kudari.exe mcp` 22.
        let list = vec![
            process(20, 11, "claude.exe"),
            process(21, 20, "kudari.com"),
            process(22, 21, "kudari.exe"),
        ];
        let own = |id| id == 21 || id == 22;
        assert_eq!(asker(&list, 22, own), Some(20));
        assert_eq!(program(&list, 22, own).as_deref(), Some("claude"));
        // Ids that Windows gave again end in a loop, which asks no one.
        let looped = vec![process(1, 2, "kudari.exe"), process(2, 1, "kudari.com")];
        assert_eq!(asker(&looped, 1, |_| true), None);
    }

    #[test]
    fn the_console_program_lies_beside_kudari() {
        let own = Path::new("C:/Program Files/Kudari/kudari.exe");
        assert!(is_console_program_of(
            Path::new("C:/Program Files/Kudari/kudari.com"),
            own
        ));
        assert!(is_console_program_of(
            Path::new("c:/program files/kudari/KUDARI-CONSOLE.EXE"),
            own
        ));
        assert!(
            !is_console_program_of(Path::new("C:/Temp/kudari.com"), own),
            "elsewhere"
        );
        assert!(!is_console_program_of(
            Path::new("C:/Program Files/Kudari/agent.exe"),
            own
        ));
    }

    #[test]
    fn the_newest_descendant_is_in_the_foreground() {
        assert_eq!(foreground(&list(), 11, |_, _| true), 16);
        assert_eq!(foreground(&list(), 14, |_, _| true), 14);
        assert_eq!(foreground(&[], 11, |_, _| true), 11);
    }

    #[test]
    fn processes_of_the_console_do_not_count() {
        let list = vec![process(11, 10, "cmd.exe"), process(13, 11, "conhost.exe")];
        assert_eq!(foreground(&list, 11, |_, _| true), 11);
    }

    #[test]
    fn the_parts_of_wsl_are_no_programs_in_it() {
        let list = vec![
            process(11, 10, "wsl.exe"),
            process(12, 11, "wsl.exe"),
            process(13, 11, "wslhost.exe"),
            process(20, 10, "cmd.exe"),
            process(21, 20, "wsl.exe"),
            process(22, 21, "wslhost.exe"),
        ];
        assert_eq!(foreground(&list, 11, |_, _| true), 11);
        // In another shell, it is a program as any other.
        assert_eq!(foreground(&list, 20, |_, _| true), 21);
    }

    #[test]
    fn a_process_older_than_its_parent_is_no_child_of_it() {
        // An updater started by a process that ended, whose id the shell 11 has now; the
        // updater runs since before the shell.
        let list = vec![process(20, 11, "updater.exe"), process(11, 10, "pwsh.exe")];
        let started = |id: u32| match id {
            20 => 100,
            11 => 500,
            _ => 900,
        };
        let counts = |parent: u32, child: &Process| started(child.id) >= started(parent);
        assert_eq!(foreground(&list, 11, counts), 11);
        // A program the shell started is its child.
        let list = vec![
            process(20, 11, "updater.exe"),
            process(11, 10, "pwsh.exe"),
            process(30, 11, "git.exe"),
        ];
        assert_eq!(foreground(&list, 11, counts), 30);
    }

    #[test]
    fn a_loop_of_reused_ids_ends() {
        let list = vec![process(1, 2, "a.exe"), process(2, 1, "b.exe"), process(3, 3, "c.exe")];
        assert!([1, 2].contains(&foreground(&list, 1, |_, _| true)));
        assert_eq!(foreground(&list, 3, |_, _| true), 3);
    }

    /// The first bytes of a program for Windows with `subsystem`.
    fn header(subsystem: u16) -> Vec<u8> {
        let mut bytes = vec![0; 0x200];
        bytes[..2].copy_from_slice(b"MZ");
        bytes[0x3c..0x40].copy_from_slice(&0x80u32.to_le_bytes());
        bytes[0x80..0x84].copy_from_slice(b"PE\0\0");
        bytes[0x80 + 92..0x80 + 94].copy_from_slice(&subsystem.to_le_bytes());
        bytes
    }

    #[test]
    fn the_header_tells_programs_with_windows() {
        assert_eq!(subsystem(&header(2)), Some(WINDOWS_SUBSYSTEM));
        assert_eq!(subsystem(&header(3)), Some(3));
        assert_eq!(subsystem(b"#!/bin/sh"), None);
        assert_eq!(subsystem(&header(2)[..0x90]), None, "cut short");
        let mut far = header(2);
        far[0x3c..0x40].copy_from_slice(&u32::MAX.to_le_bytes());
        assert_eq!(subsystem(&far), None);
    }

    #[test]
    fn names_lose_their_extension() {
        assert_eq!(name(&list(), 11).as_deref(), Some("pwsh"));
        assert_eq!(name(&list(), 15).as_deref(), Some("ssh"));
        assert_eq!(name(&list(), 4).as_deref(), Some("System"));
        assert_eq!(name(&[process(1, 0, ".exe")], 1).as_deref(), Some(""));
        assert_eq!(name(&[process(1, 0, "é")], 1).as_deref(), Some("é"));
        assert_eq!(name(&list(), 99), None);
    }
}
