// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! The programs of a terminal on Windows, from the list of processes. Windows tells neither
//! the working directory nor the command line of another process without reading its
//! memory, so the directory comes from the marks of the shell and the command line is the
//! name of the program alone.

use std::collections::HashMap;
use std::io::Read as _;
use std::os::windows::ffi::OsStringExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{CloseHandle, FILETIME, HANDLE, INVALID_HANDLE_VALUE};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows_sys::Win32::System::Threading::{
    GetProcessTimes, OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_TERMINATE,
    QueryFullProcessImageNameW, TerminateProcess,
};

use super::tree::{self, Process};
use super::{Programs, Signal};

/// How long a look at the processes serves what is only shown. Windows lists every process
/// of the system for it, and the poll of the window asks three times for each terminal every
/// half second: the title, the name of the program and whether it is busy.
const RECENT: Duration = Duration::from_millis(200);

/// The last list of processes, shared by all terminals.
static SNAPSHOT: Mutex<Option<(Instant, Arc<Vec<Process>>)>> = Mutex::new(None);

/// The processes of a moment ago, or now if that list is older than [`RECENT`].
fn recent_processes() -> Arc<Vec<Process>> {
    let mut snapshot = SNAPSHOT.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some((taken, processes)) = snapshot.as_ref()
        && taken.elapsed() < RECENT
    {
        return Arc::clone(processes);
    }
    let processes = Arc::new(processes());
    *snapshot = Some((Instant::now(), Arc::clone(&processes)));
    processes
}

/// The shell of a `ConPTY` and what it runs.
pub struct Console {
    shell: u32,
    /// When the shell started; `None` once it ended.
    shell_start: Option<u64>,
    /// Whether the programs at these paths have windows; see [`tree::subsystem`].
    with_windows: Mutex<HashMap<PathBuf, bool>>,
    /// The program in the foreground a moment ago; see [`RECENT`].
    recent: Mutex<Option<Recent>>,
}

/// A look at the processes of a console that serves for [`RECENT`].
struct Recent {
    taken: Instant,
    processes: Arc<Vec<Process>>,
    foreground: u32,
}

impl Console {
    /// The console whose shell has the process id `shell`.
    #[must_use]
    pub fn new(shell: u32) -> Self {
        Self {
            shell,
            shell_start: start_time(shell),
            with_windows: Mutex::default(),
            recent: Mutex::default(),
        }
    }

    /// Whether process `id` runs a program with windows, such as Notepad, which the shell
    /// starts and returns to its prompt from: it is no program in the terminal.
    fn has_windows(&self, id: u32) -> bool {
        let Some(path) = image(id) else {
            return false;
        };
        let mut known = self
            .with_windows
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *known.entry(path).or_insert_with_key(|path| {
            let mut header = Vec::with_capacity(4096);
            std::fs::File::open(path)
                .and_then(|file| file.take(4096).read_to_end(&mut header))
                .is_ok_and(|_| tree::subsystem(&header) == Some(tree::WINDOWS_SUBSYSTEM))
        })
    }

    /// The program in the foreground now, from a fresh list: for what acts on it, such as
    /// ending it or letting marks of the shell count.
    fn foreground(&self) -> (Arc<Vec<Process>>, u32) {
        let processes = Arc::new(processes());
        let foreground = self.foreground_in(&processes);
        (processes, foreground)
    }

    /// The program in the foreground a moment ago, for what is only shown.
    fn foreground_recent(&self) -> (Arc<Vec<Process>>, u32) {
        let mut recent = self.recent.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(look) = recent.as_ref()
            && look.taken.elapsed() < RECENT
        {
            return (Arc::clone(&look.processes), look.foreground);
        }
        let processes = recent_processes();
        let foreground = self.foreground_in(&processes);
        *recent = Some(Recent {
            taken: Instant::now(),
            processes: Arc::clone(&processes),
            foreground,
        });
        (processes, foreground)
    }

    fn foreground_in(&self, processes: &[Process]) -> u32 {
        let started = |id: u32| {
            if id == self.shell {
                self.shell_start
            } else {
                start_time(id)
            }
        };
        // A process counts as a child only if it started after its parent; one that cannot
        // be opened does not count, so that nothing unchecked is ever ended.
        let counts = |parent: u32, child: &Process| {
            started(parent)
                .zip(start_time(child.id))
                .is_some_and(|(parent, child)| child >= parent)
                && !self.has_windows(child.id)
        };
        tree::foreground(processes, self.shell, counts)
    }
}

/// When the process of `handle` started, in the ticks of Windows.
fn creation_time(handle: HANDLE) -> Option<u64> {
    // SAFETY: the times are valid for the call, and a stale handle only makes it fail.
    unsafe {
        let mut times = [std::mem::zeroed::<FILETIME>(); 4];
        let [created, exited, kernel, user] = &mut times;
        (GetProcessTimes(handle, created, exited, kernel, user) != 0)
            .then(|| u64::from(times[0].dwHighDateTime) << 32 | u64::from(times[0].dwLowDateTime))
    }
}

/// When process `id` started; `None` if it cannot be opened.
fn start_time(id: u32) -> Option<u64> {
    // SAFETY: plain system calls on a handle that is checked and closed again.
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, id);
        if process.is_null() {
            return None;
        }
        let started = creation_time(process);
        CloseHandle(process);
        started
    }
}

/// The physical memory of this computer in bytes.
pub(super) fn total_memory() -> Option<u64> {
    // SAFETY: the structure is valid for the call and says its own size, as Windows wants.
    unsafe {
        let mut status = std::mem::zeroed::<MEMORYSTATUSEX>();
        status.dwLength = u32::try_from(std::mem::size_of::<MEMORYSTATUSEX>()).ok()?;
        (GlobalMemoryStatusEx(&raw mut status) != 0).then_some(status.ullTotalPhys)
    }
}

/// The name of the program behind process `pid`; for `kudari mcp`, the binary `own`, the
/// agent which started it.
pub(super) fn program(pid: u32, own: Option<&Path>) -> Option<String> {
    tree::program(&processes(), pid, |id| is_own(id, own))
}

/// Process `pid` and its parents. Windows gives the ids of processes that ended to new ones,
/// so a parent counts only where it started before its child.
pub(super) fn ancestors(pid: u32) -> Vec<u32> {
    let processes = processes();
    tree::ancestors(pid, |id| {
        let parent = processes.iter().find(|process| process.id == id)?.parent;
        match (start_time(parent), start_time(id)) {
            (Some(parent_start), Some(start)) if parent_start <= start => Some(parent),
            _ => None,
        }
    })
}

/// Where the program behind process `pid` lies; for `kudari mcp`, the binary `own`, that of
/// the agent which started it.
pub(super) fn program_path(pid: u32, own: Option<&Path>) -> Option<PathBuf> {
    image(tree::asker(&processes(), pid, |id| is_own(id, own))?)
}

/// Whether process `id` is Kudari, the binary `own`, or the console program beside it.
fn is_own(id: u32, own: Option<&Path>) -> bool {
    let (Some(own), Some(image)) = (own, image(id)) else {
        return false;
    };
    let canonical = |path: &Path| std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    same_file(&image, own) || tree::is_console_program_of(&canonical(&image), &canonical(own))
}

/// Whether two paths name the same file, as Windows ignores case.
fn same_file(one: &Path, other: &Path) -> bool {
    match (std::fs::canonicalize(one), std::fs::canonicalize(other)) {
        (Ok(one), Ok(other)) => one.as_os_str().eq_ignore_ascii_case(other.as_os_str()),
        _ => false,
    }
}

/// The path of the program of process `pid`.
fn image(pid: u32) -> Option<PathBuf> {
    let mut path = vec![0u16; 32_768];
    let mut length = path.len() as u32;
    // SAFETY: plain system calls on a handle that is checked and closed again; the buffer
    // holds `length` units.
    let found = unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if process.is_null() {
            return None;
        }
        let found = QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, path.as_mut_ptr(), &raw mut length);
        CloseHandle(process);
        found != 0
    };
    let path = path.get(..length as usize).filter(|_| found)?;
    Some(PathBuf::from(std::ffi::OsString::from_wide(path)))
}

/// All processes, in the order Windows lists them, which is roughly the order they started.
fn processes() -> Vec<Process> {
    let mut found = Vec::new();
    // SAFETY: plain system calls; the entry is valid for each and the snapshot is closed at
    // the end.
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snapshot == INVALID_HANDLE_VALUE {
            return found;
        }
        let mut entry: PROCESSENTRY32W = std::mem::zeroed();
        entry.dwSize = size_of::<PROCESSENTRY32W>() as u32;
        let mut more = Process32FirstW(snapshot, &raw mut entry) != 0;
        while more {
            let length = entry
                .szExeFile
                .iter()
                .position(|&unit| unit == 0)
                .unwrap_or(entry.szExeFile.len());
            found.push(Process {
                id: entry.th32ProcessID,
                parent: entry.th32ParentProcessID,
                name: String::from_utf16_lossy(entry.szExeFile.get(..length).unwrap_or_default()),
            });
            more = Process32NextW(snapshot, &raw mut entry) != 0;
        }
        CloseHandle(snapshot);
    }
    found
}

impl Programs for Console {
    fn is_busy(&self) -> bool {
        self.foreground().1 != self.shell
    }

    fn shell(&self) -> Option<u32> {
        (self.shell != 0).then_some(self.shell)
    }

    fn is_busy_recent(&self) -> bool {
        self.foreground_recent().1 != self.shell
    }

    fn working_directory(&self) -> Option<PathBuf> {
        None
    }

    fn name(&self) -> Option<String> {
        let (processes, foreground) = self.foreground_recent();
        tree::name(&processes, foreground)
    }

    fn arguments(&self) -> Option<Vec<String>> {
        let (processes, foreground) = self.foreground_recent();
        let process = processes.iter().find(|process| process.id == foreground)?;
        Some(vec![process.name.clone()])
    }

    /// Interrupting is Ctrl+C, which the terminal types; terminating and killing end the
    /// program in the foreground.
    fn signal(&self, signal: Signal) {
        if !matches!(signal, Signal::Terminate | Signal::Kill) {
            return;
        }
        let (_, foreground) = self.foreground();
        // SAFETY: plain system calls on a handle that is checked and closed again.
        unsafe {
            let process = OpenProcess(PROCESS_TERMINATE | PROCESS_QUERY_LIMITED_INFORMATION, 0, foreground);
            if !process.is_null() {
                // Its id can have gone to another process since the list: only one that
                // started with the shell or after it ends.
                let ours = creation_time(process)
                    .zip(self.shell_start)
                    .is_some_and(|(started, shell)| started >= shell);
                if ours {
                    TerminateProcess(process, 1);
                }
                CloseHandle(process);
            }
        }
    }

    fn supports(&self, signal: Signal) -> bool {
        matches!(signal, Signal::Interrupt | Signal::Terminate | Signal::Kill)
    }

    /// The console has no flow control to switch.
    fn set_flow_control(&self, _enabled: bool) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_memory_of_the_computer_is_what_is_built_in_less_what_firmware_keeps() {
        use windows_sys::Win32::System::SystemInformation::GetPhysicallyInstalledSystemMemory;

        let total = crate::process::total_memory().expect("the memory of the computer");
        // The memory built in, in KiB, as the firmware tells it, which some virtual machines
        // do not: of that, Windows uses a little less.
        let mut installed = 0_u64;
        // SAFETY: the number is valid for the call.
        if unsafe { GetPhysicallyInstalledSystemMemory(&raw mut installed) } != 0 {
            let installed = installed * 1024;
            assert!(total <= installed, "{total} of {installed}");
            assert!(total > installed / 2, "{total} of {installed}");
        } else {
            assert!(total > 512 << 20, "{total}");
        }
    }

    #[test]
    fn what_is_only_shown_shares_one_list_of_processes_for_a_moment() {
        let shell = std::process::id();
        // A busy machine may take longer than the moment between two questions; then the
        // test asks again rather than failing.
        let shared = (0..20).find_map(|_| {
            let (one, two) = (Console::new(shell), Console::new(shell));
            let asked = Instant::now();
            // Two terminals, three questions each, as the poll asks them: one list.
            let (first, _) = one.foreground_recent();
            let (second, _) = two.foreground_recent();
            let _ = (one.name(), two.arguments(), one.is_busy_recent());
            let (third, _) = one.foreground_recent();
            (asked.elapsed() < RECENT / 2).then(|| {
                Arc::ptr_eq(&first, &second)
                    && Arc::ptr_eq(&first, &third)
                    // Ending a program or letting marks of the shell count looks again now.
                    && !Arc::ptr_eq(&first, &one.foreground().0)
            })
        });
        assert_eq!(shared, Some(true));
        let console = Console::new(shell);
        let (first, _) = console.foreground_recent();
        std::thread::sleep(RECENT + Duration::from_millis(50));
        assert!(
            !Arc::ptr_eq(&first, &console.foreground_recent().0),
            "a new look after a moment"
        );
    }

    #[test]
    fn a_program_that_the_shell_started_is_in_the_foreground() {
        // A look at all processes from just before the program starts, as another terminal,
        // or another test, may have taken one: the name, which is only shown, comes from it
        // for a moment, while whether the shell is busy is asked anew. So both are waited for.
        let _ = recent_processes();
        let mut shell = std::process::Command::new("cmd.exe")
            .args(["/c", "ping -n 6 127.0.0.1 > nul"])
            .spawn()
            .unwrap();
        let console = Console::new(shell.id());
        let mut seen = (false, None);
        for _ in 0..50 {
            seen = (console.is_busy(), console.name());
            if seen.0 && seen.1.as_deref().is_some_and(|name| name.eq_ignore_ascii_case("ping")) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        let _ = shell.kill();
        let _ = shell.wait();
        let (busy, name) = seen;
        assert!(busy, "{name:?}");
        assert!(name.is_some_and(|name| name.eq_ignore_ascii_case("ping")));
    }

    #[test]
    fn a_program_with_windows_leaves_the_shell_in_the_foreground() {
        // As `charmap` typed at the prompt: the shell starts it and waits for the next command.
        let mut shell = std::process::Command::new("powershell.exe")
            .args([
                "-NoProfile",
                "-Command",
                "$p = Start-Process charmap -PassThru; Start-Sleep 30; $p | Stop-Process",
            ])
            .spawn()
            .unwrap();
        let console = Console::new(shell.id());
        // PowerShell can take its time to start on a machine that just booted.
        let charmap = (0..200).find_map(|_| {
            let (processes, _) = console.foreground();
            let found = processes
                .iter()
                .find(|process| process.parent == shell.id() && process.name.eq_ignore_ascii_case("charmap.exe"))
                .map(|process| process.id);
            if found.is_none() {
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
            found
        });
        let (_, foreground) = console.foreground();
        let busy = console.is_busy();
        if let Some(charmap) = charmap {
            let _ = std::process::Command::new("taskkill")
                .args(["/F", "/PID", &charmap.to_string()])
                .output();
        }
        let _ = shell.kill();
        let _ = shell.wait();
        assert!(charmap.is_some(), "charmap did not start");
        assert!(!busy, "foreground {foreground}");
    }

    #[test]
    fn a_process_that_is_gone_has_no_start() {
        assert!(start_time(std::process::id()).is_some());
        assert_eq!(start_time(u32::MAX - 2), None);
    }
}
