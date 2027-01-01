// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! The programs of a terminal on Linux and macOS: the foreground process group of the PTY, and
//! what the system tells about it, which is a [`Table`]: `/proc` on Linux, libproc and `sysctl`
//! on macOS.

#[cfg(target_os = "macos")]
mod darwin;

use std::os::fd::{AsFd, AsRawFd, OwnedFd, RawFd};
use std::path::{Path, PathBuf};

use super::{Programs, Signal};

/// What the system tells about a process. A process that is gone tells nothing.
pub trait Table: Send + Sync {
    fn status(&self, pid: i32) -> Option<Status>;
    /// The children of process `pid`, in the order they started.
    fn children(&self, pid: i32) -> Vec<i32>;
    fn working_directory(&self, pid: i32) -> Option<PathBuf>;
    /// The name that the program gives itself, as it is.
    fn name(&self, pid: i32) -> Option<String>;
    /// The command line, starting with the program.
    fn arguments(&self, pid: i32) -> Option<Vec<String>>;
    /// Whether the process runs as root, by its effective user.
    fn is_root(&self, pid: i32) -> bool;
    /// Where the program lies, which a program cannot choose as it chooses its name.
    fn executable(&self, pid: i32) -> Option<PathBuf>;
}

/// Where a process stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Status {
    /// Not a zombie, which has ended and only waits for its parent.
    pub runs: bool,
    pub parent: i32,
    pub group: i32,
}

/// The table of this system.
#[cfg(not(target_os = "macos"))]
pub type System = Proc;
#[cfg(target_os = "macos")]
pub type System = darwin::Darwin;

#[cfg(any(not(target_os = "macos"), test))]
/// The table of Linux: a `/proc`, or a copy of one for a test.
pub struct Proc {
    root: PathBuf,
}

#[cfg(any(not(target_os = "macos"), test))]
impl Default for Proc {
    fn default() -> Self {
        Self::at(Path::new("/proc"))
    }
}

#[cfg(any(not(target_os = "macos"), test))]
impl Proc {
    pub fn at(root: &Path) -> Self {
        Self {
            root: root.to_path_buf(),
        }
    }

    fn file(&self, pid: i32, name: &str) -> PathBuf {
        self.root.join(pid.to_string()).join(name)
    }
}

#[cfg(any(not(target_os = "macos"), test))]
impl Table for Proc {
    fn status(&self, pid: i32) -> Option<Status> {
        let stat = std::fs::read_to_string(self.file(pid, "stat")).ok()?;
        // The name in parentheses can contain spaces; the state, the parent and the group
        // follow it.
        let mut fields = stat.rsplit_once(')')?.1.split_whitespace();
        let state = fields.next()?;
        let mut number = || fields.next()?.parse::<i32>().ok();
        Some(Status {
            runs: state != "Z",
            parent: number()?,
            group: number()?,
        })
    }

    fn children(&self, pid: i32) -> Vec<i32> {
        let path = self
            .root
            .join(pid.to_string())
            .join("task")
            .join(pid.to_string())
            .join("children");
        std::fs::read_to_string(path)
            .unwrap_or_default()
            .split_whitespace()
            .filter_map(|child| child.parse().ok())
            .collect()
    }

    fn working_directory(&self, pid: i32) -> Option<PathBuf> {
        std::fs::read_link(self.file(pid, "cwd")).ok()
    }

    fn name(&self, pid: i32) -> Option<String> {
        let name = std::fs::read_to_string(self.file(pid, "comm")).ok()?;
        Some(name.strip_suffix('\n').unwrap_or(&name).to_string())
    }

    fn arguments(&self, pid: i32) -> Option<Vec<String>> {
        let command_line = std::fs::read(self.file(pid, "cmdline")).ok()?;
        let mut arguments: Vec<String> = command_line
            .split(|byte| *byte == 0)
            .map(|part| String::from_utf8_lossy(part).into_owned())
            .collect();
        // The arguments end with a zero byte each.
        if arguments.last().is_some_and(String::is_empty) {
            arguments.pop();
        }
        Some(arguments)
    }

    fn is_root(&self, pid: i32) -> bool {
        std::fs::read_to_string(self.file(pid, "status")).is_ok_and(|status| is_root_status(&status))
    }

    fn executable(&self, pid: i32) -> Option<PathBuf> {
        std::fs::read_link(self.file(pid, "exe")).ok()
    }
}

/// The PTY of a terminal and the shell on it.
pub struct Pty<T = System> {
    /// A descriptor of its own of the PTY: the loop of the terminal closes its one when it
    /// ends, and the number of that one goes to the next terminal that opens.
    fd: Option<OwnedFd>,
    shell: i32,
    table: T,
}

impl Pty {
    /// The PTY of `file`, and the process id of its shell.
    ///
    /// # Errors
    /// When no descriptor is left for a copy of the one of `file`.
    pub fn of(file: &impl AsFd, shell: i32) -> std::io::Result<Self> {
        Ok(Self {
            fd: Some(file.as_fd().try_clone_to_owned()?),
            shell,
            table: System::default(),
        })
    }
}

impl<T: Table> Pty<T> {
    fn raw(&self) -> RawFd {
        self.fd.as_ref().map_or(-1, AsRawFd::as_raw_fd)
    }

    /// The process group in the foreground of the PTY, if it tells one.
    fn foreground_group(&self) -> Option<i32> {
        // SAFETY: plain system call; a descriptor of no terminal only makes it fail.
        let group = unsafe { libc::tcgetpgrp(self.raw()) };
        (group > 0).then_some(group)
    }

    /// The process group in the foreground of the PTY, or the shell.
    fn foreground(&self) -> i32 {
        self.foreground_group().unwrap_or(self.shell)
    }

    /// A living process of the group `group`, to ask the system about: its leader, or when
    /// the leader is gone, as `cat` ends first in `cat file | less`, the last child of the
    /// shell in the group, the end of the pipeline.
    fn member(&self, group: i32) -> i32 {
        if self.lives_in(group, group) {
            return group;
        }
        self.table
            .children(self.shell)
            .into_iter()
            .rev()
            .find(|child| self.lives_in(*child, group))
            .unwrap_or(group)
    }

    /// Whether process `pid` runs, not a zombie, in the group `group`.
    fn lives_in(&self, pid: i32, group: i32) -> bool {
        self.table
            .status(pid)
            .is_some_and(|status| status.runs && status.group == group)
    }

    /// Whether `group` is that of the shell. The login shell of macOS is a child of `login`, which
    /// waits for it, and leads a group of its own.
    fn is_shell(&self, group: i32) -> bool {
        group == self.shell
            || self.table.executable(self.shell).as_deref() == Some(Path::new("/usr/bin/login"))
                && self
                    .table
                    .status(group)
                    .is_some_and(|status| status.parent == self.shell)
    }

    /// The program in the foreground as it is now, to ask the system about.
    fn look(&self) -> Foreground<'_, T> {
        let group = self.foreground();
        Foreground {
            pty: self,
            busy: !self.is_shell(group),
            pid: self.member(group),
        }
    }
}

/// One look at the program in the foreground of a PTY: which one it is was found once, and
/// what the system tells about it is asked for when asked.
struct Foreground<'a, T> {
    pty: &'a Pty<T>,
    busy: bool,
    pid: i32,
}

impl<T: Table> Programs for Foreground<'_, T> {
    fn is_root(&self) -> bool {
        self.pty.table.is_root(self.pid)
    }

    fn is_busy(&self) -> bool {
        self.busy
    }

    fn working_directory(&self) -> Option<PathBuf> {
        let table = &self.pty.table;
        table
            .working_directory(self.pid)
            .or_else(|| table.working_directory(self.pty.shell))
    }

    fn name(&self) -> Option<String> {
        self.pty.table.name(self.pid).map(|name| name.trim().to_string())
    }

    fn arguments(&self) -> Option<Vec<String>> {
        self.pty.table.arguments(self.pid)
    }

    fn signal(&self, signal: Signal) {
        self.pty.signal(signal);
    }

    fn supports(&self, signal: Signal) -> bool {
        self.pty.supports(signal)
    }

    fn set_flow_control(&self, enabled: bool) {
        self.pty.set_flow_control(enabled);
    }

    fn hang_up(&self) {
        self.pty.hang_up();
    }
}

/// The command line in what `KERN_PROCARGS2` of macOS gives: the number of arguments, the
/// path of the program, zero bytes, and then the arguments, each ending with a zero byte, before
/// the environment.
#[cfg(any(target_os = "macos", test))]
fn process_arguments(buffer: &[u8]) -> Option<Vec<String>> {
    let (count, rest) = buffer.split_first_chunk::<4>()?;
    let count = usize::try_from(i32::from_ne_bytes(*count)).ok()?;
    let after_path = rest.iter().position(|byte| *byte == 0)?;
    let rest = rest.get(after_path..)?;
    let start = rest.iter().position(|byte| *byte != 0)?;
    let arguments: Vec<String> = rest
        .get(start..)?
        .split(|byte| *byte == 0)
        .take(count)
        .map(|part| String::from_utf8_lossy(part).into_owned())
        .collect();
    (arguments.len() == count).then_some(arguments)
}

#[cfg(any(not(target_os = "macos"), test))]
/// Whether the effective user in the `Uid:` line of `/proc/<pid>/status` is root.
fn is_root_status(status: &str) -> bool {
    status
        .lines()
        .find_map(|line| line.strip_prefix("Uid:"))
        .and_then(|ids| ids.split_whitespace().nth(1))
        == Some("0")
}

impl<T: Table> Programs for Pty<T> {
    fn is_root(&self) -> bool {
        self.look().is_root()
    }

    fn shell(&self) -> Option<u32> {
        u32::try_from(self.shell).ok()
    }

    fn is_busy(&self) -> bool {
        !self.is_shell(self.foreground())
    }

    fn working_directory(&self) -> Option<PathBuf> {
        self.look().working_directory()
    }

    fn name(&self) -> Option<String> {
        self.look().name()
    }

    fn arguments(&self) -> Option<Vec<String>> {
        self.look().arguments()
    }

    fn now(&self) -> Box<dyn Programs + '_> {
        Box::new(self.look())
    }

    fn signal(&self, signal: Signal) {
        let number = match signal {
            Signal::Stop => libc::SIGSTOP,
            Signal::Continue => libc::SIGCONT,
            Signal::Hangup => libc::SIGHUP,
            Signal::Interrupt => libc::SIGINT,
            Signal::Terminate => libc::SIGTERM,
            Signal::Kill => libc::SIGKILL,
            Signal::User1 => libc::SIGUSR1,
            Signal::User2 => libc::SIGUSR2,
        };
        // Only to a group that the PTY tells: the id of the shell can belong to another
        // process by now, once the shell ended.
        if let Some(group) = self.foreground_group() {
            // SAFETY: plain system call; the process group may be gone, which only fails.
            unsafe { libc::killpg(group, number) };
        }
    }

    fn supports(&self, _signal: Signal) -> bool {
        true
    }

    /// A stopped process gets its hangup only when it runs again, which the kernel sees to
    /// when a terminal goes; `alacritty_terminal` sends the hangup alone and then waits for
    /// the shell, forever if it is stopped. The shell is not waited for yet, so its id is
    /// still its own.
    fn hang_up(&self) {
        let groups = [
            Some(self.shell),
            self.foreground_group().filter(|group| *group != self.shell),
        ];
        for group in groups.into_iter().flatten() {
            // SAFETY: plain system calls; a group that is gone only makes them fail.
            unsafe {
                libc::killpg(group, libc::SIGHUP);
                libc::killpg(group, libc::SIGCONT);
            }
        }
    }

    fn set_flow_control(&self, enabled: bool) {
        // SAFETY: `attributes` is valid for both calls, and a stale descriptor only makes
        // them fail.
        unsafe {
            let mut attributes = std::mem::zeroed::<libc::termios>();
            if libc::tcgetattr(self.raw(), &raw mut attributes) == 0 {
                if enabled {
                    attributes.c_iflag |= libc::IXON;
                } else {
                    attributes.c_iflag &= !libc::IXON;
                }
                libc::tcsetattr(self.raw(), libc::TCSANOW, &raw const attributes);
            }
        }
    }
}

/// The process behind process `pid`: for `kudari mcp`, the binary `own`, the agent which
/// started it.
fn asker(table: &impl Table, pid: u32, own: Option<&Path>) -> Option<i32> {
    let pid = i32::try_from(pid).ok()?;
    let is_own = own.is_some_and(|own| table.executable(pid).is_some_and(|exe| exe == own));
    if !is_own {
        return Some(pid);
    }
    Some(table.status(pid)?.parent)
}

/// The parent of process `pid`.
fn parent(table: &impl Table, pid: u32) -> Option<u32> {
    u32::try_from(table.status(i32::try_from(pid).ok()?)?.parent).ok()
}

/// Process `pid` and its parents.
pub(super) fn ancestors(table: &impl Table, pid: u32) -> Vec<u32> {
    super::tree::ancestors(pid, |id| parent(table, id))
}

/// The name of the program behind process `pid`. For `kudari mcp`, the binary `own`, that
/// is the agent which started it. Programs choose their own names, so this is only a hint.
pub(super) fn program(table: &impl Table, pid: u32, own: Option<&Path>) -> Option<String> {
    let name: String = table
        .name(asker(table, pid, own)?)?
        .chars()
        .filter(|character| !character.is_control())
        .collect();
    let name = name.trim();
    (!name.is_empty()).then(|| name.to_string())
}

/// Where the program behind process `pid` lies, as the system tells it: unlike the name, a
/// program cannot choose it. For `kudari mcp`, the binary `own`, that of the agent which
/// started it. On Linux, a program deleted since it started ends in ` (deleted)`.
pub(super) fn program_path(table: &impl Table, pid: u32, own: Option<&Path>) -> Option<PathBuf> {
    table.executable(asker(table, pid, own)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_command_line_comes_from_what_macos_gives() {
        let mut buffer = 3_i32.to_ne_bytes().to_vec();
        buffer.extend_from_slice(b"/usr/bin/ssh\0\0\0\0ssh\0-p\x002222\0HOME=/Users/ada\0");
        assert_eq!(process_arguments(&buffer).unwrap(), ["ssh", "-p", "2222"]);
        // The environment is not among the arguments, and too few of them are none.
        let mut short = 5_i32.to_ne_bytes().to_vec();
        short.extend_from_slice(b"/bin/sh\0sh\0-c\0");
        assert_eq!(process_arguments(&short), None);
        assert_eq!(process_arguments(b"\x01\0"), None);
        assert_eq!(process_arguments(&[]), None);
    }

    #[test]
    fn the_effective_user_tells_root() {
        assert!(is_root_status("Name:\tsudo\nUid:\t1000\t0\t0\t0\n"));
        assert!(!is_root_status("Uid:\t0\t1000\t1000\t1000\n"));
        assert!(!is_root_status("Name:\tbash\n"));
    }

    /// A fake `/proc` with one process, the shell, since no descriptor means no foreground.
    fn shell(root: &Path) -> Pty<Proc> {
        let directory = root.join("42");
        std::fs::create_dir_all(&directory).unwrap();
        std::fs::write(directory.join("comm"), "zsh\n").unwrap();
        std::fs::write(directory.join("cmdline"), b"ssh\0-p\x002222\0ada@box\0").unwrap();
        std::os::unix::fs::symlink("/work", directory.join("cwd")).unwrap();
        Pty {
            fd: None,
            shell: 42,
            table: Proc::at(root),
        }
    }

    /// A new PTY, its master and its other end.
    fn open_pty() -> (std::fs::File, std::fs::File) {
        let (mut master, mut other) = (-1, -1);
        // SAFETY: two out parameters; the names and settings may be null.
        let opened = unsafe {
            libc::openpty(
                &raw mut master,
                &raw mut other,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            )
        };
        assert_eq!(opened, 0);
        // SAFETY: new descriptors that nothing else owns.
        unsafe {
            (
                std::os::fd::FromRawFd::from_raw_fd(master),
                std::os::fd::FromRawFd::from_raw_fd(other),
            )
        }
    }

    #[test]
    fn a_pipeline_whose_leader_ended_shows_its_last_program() {
        // `cat file | less`: cat, 100, led the group and ended; less, 101, runs on, and an
        // ended child of the group, 102, is a zombie.
        let root = std::env::temp_dir().join(format!("kudari-pty-group-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let pty = shell(&root);
        let task = root.join("42/task/42");
        std::fs::create_dir_all(&task).unwrap();
        std::fs::write(task.join("children"), "100 101 102 ").unwrap();
        for (pid, stat) in [("101", "101 (less) S 42 100 100"), ("102", "102 (x y) Z 42 100 100")] {
            std::fs::create_dir_all(root.join(pid)).unwrap();
            std::fs::write(root.join(pid).join("stat"), stat).unwrap();
        }
        std::fs::write(root.join("101/comm"), "less\n").unwrap();
        assert_eq!(pty.member(100), 101);
        // A leader that runs is the group's.
        std::fs::create_dir_all(root.join("100")).unwrap();
        std::fs::write(root.join("100/stat"), "100 (cat) R 42 100 100").unwrap();
        assert_eq!(pty.member(100), 100);
        // A group with nobody left stays as it is.
        assert_eq!(pty.member(300), 300);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn the_number_of_the_pty_stays_its_own() {
        let (master, _other) = open_pty();
        let pty = Pty::of(&master, 1).unwrap();
        let number = master.as_raw_fd();
        // The loop of the terminal ends and closes its descriptor, whose number the next
        // terminal that opens can get. The one of the PTY is another, and still open.
        drop(master);
        assert_ne!(pty.raw(), number);
        // SAFETY: a plain query of a descriptor.
        assert_ne!(unsafe { libc::fcntl(pty.raw(), libc::F_GETFD) }, -1);
    }

    #[test]
    fn signals_go_only_to_a_group_that_the_pty_tells() {
        use std::os::unix::process::CommandExt;

        // A PTY whose group is not known, and a process with the id of its shell, which
        // leads its group of processes, as a shell does.
        let mut process = std::process::Command::new("sleep")
            .arg("5")
            .process_group(0)
            .spawn()
            .unwrap();
        let (reading, _writing) = std::io::pipe().unwrap();
        let pty = Pty::of(&reading, process.id() as i32).unwrap();
        pty.signal(Signal::Kill);
        std::thread::sleep(std::time::Duration::from_millis(200));
        let alive = process.try_wait().unwrap().is_none();
        let _ = process.kill();
        let _ = process.wait();
        assert!(alive, "the process with the id of the shell was ended");
    }

    #[test]
    fn a_look_at_the_programs_finds_the_foreground_once() {
        let root = std::env::temp_dir().join(format!("kudari-pty-look-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let pty = shell(&root);
        std::fs::write(root.join("42/stat"), "42 (zsh) S 1 42 42").unwrap();
        let now = pty.now();
        assert_eq!(now.name().as_deref(), Some("zsh"));
        // The leader of the group ends, and the end of its pipeline, 43, is what the PTY shows
        // from now on; the look taken before stays with the program it found.
        std::fs::remove_file(root.join("42/stat")).unwrap();
        std::fs::create_dir_all(root.join("42/task/42")).unwrap();
        std::fs::write(root.join("42/task/42/children"), "43").unwrap();
        std::fs::create_dir_all(root.join("43")).unwrap();
        std::fs::write(root.join("43/stat"), "43 (less) S 42 42 42").unwrap();
        std::fs::write(root.join("43/comm"), "less\n").unwrap();
        assert_eq!(pty.name().as_deref(), Some("less"));
        assert_eq!(now.name().as_deref(), Some("zsh"));
        assert!(!now.is_busy());
        assert_eq!(now.working_directory(), Some(PathBuf::from("/work")));
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn proc_tells_about_the_shell() {
        let root = std::env::temp_dir().join(format!("kudari-pty-proc-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let pty = shell(&root);
        assert!(!pty.is_busy());
        assert_eq!(pty.name().as_deref(), Some("zsh"));
        assert_eq!(pty.working_directory(), Some(PathBuf::from("/work")));
        assert_eq!(pty.arguments().unwrap(), ["ssh", "-p", "2222", "ada@box"]);
        assert!(pty.supports(Signal::User2));
        // Without a PTY, these only fail.
        pty.set_flow_control(true);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn the_shell_that_login_starts_is_no_program_in_it() {
        let root = std::env::temp_dir().join(format!("kudari-pty-login-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let pty = shell(&root);
        // 42 starts 43, which starts 44.
        for (pid, parent) in [(43, 42), (44, 43)] {
            std::fs::create_dir_all(root.join(pid.to_string())).unwrap();
            let stat = format!("{pid} (program) S {parent} {pid} 42");
            std::fs::write(root.join(pid.to_string()).join("stat"), stat).unwrap();
        }
        assert!(pty.is_shell(42) && !pty.is_shell(43), "a program in a shell");
        std::os::unix::fs::symlink("/usr/bin/login", root.join("42/exe")).unwrap();
        assert!(pty.is_shell(42) && pty.is_shell(43));
        assert!(!pty.is_shell(44) && !pty.is_shell(45));
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn the_program_behind_kudari_mcp_is_its_parent() {
        let root = std::env::temp_dir().join(format!("kudari-agent-proc-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let own = root.join("kudari");
        let process = |pid: u32, comm: &str, exe: &Path, stat: &str| {
            let directory = root.join(pid.to_string());
            std::fs::create_dir_all(&directory).unwrap();
            std::fs::write(directory.join("comm"), comm).unwrap();
            std::fs::write(directory.join("stat"), stat).unwrap();
            std::os::unix::fs::symlink(exe, directory.join("exe")).unwrap();
        };
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(&own, "").unwrap();
        process(10, "claude\n", Path::new("/usr/bin/node"), "10 (claude) S 1 10 10");
        process(11, "kudari\n", &own, "11 (kudari (mcp)) S 10 11 11");
        process(12, "evil\x1b[2J\n", Path::new("/tmp/evil"), "12 (evil) S 1 12 12");
        process(13, "\n", Path::new("/tmp/blank"), "13 () S 1 13 13");
        let table = Proc::at(&root);
        assert_eq!(program(&table, 11, Some(&own)).as_deref(), Some("claude"));
        assert_eq!(program(&table, 11, None).as_deref(), Some("kudari"));
        assert_eq!(program(&table, 10, Some(&own)).as_deref(), Some("claude"));
        assert_eq!(program(&table, 12, Some(&own)).as_deref(), Some("evil[2J"));
        assert_eq!(program(&table, 13, Some(&own)), None);
        assert_eq!(program(&table, 99, Some(&own)), None);
        // Its place, which it cannot choose as it chooses its name.
        assert_eq!(
            program_path(&table, 11, Some(&own)),
            Some(PathBuf::from("/usr/bin/node"))
        );
        assert_eq!(program_path(&table, 11, None), Some(own.clone()));
        assert_eq!(program_path(&table, 12, Some(&own)), Some(PathBuf::from("/tmp/evil")));
        assert_eq!(program_path(&table, 99, Some(&own)), None);
        std::fs::remove_dir_all(&root).unwrap();
    }
}
