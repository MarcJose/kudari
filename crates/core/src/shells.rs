// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! The shells a new tab can start, and what Kudari adds to them so that they mark their
//! prompt and report their directory (see [`crate::marks`]).
//!
//! On Windows these are the Command Prompt, Windows PowerShell, PowerShell 7 and every WSL
//! distribution. On Linux and macOS they are the [well-known ones](UNIX) that are installed, and
//! a terminal starts the login shell without a choice. Shells in WSL are Linux shells; like those of
//! Linux and macOS, they set up their marks themselves.

use std::fmt::Write as _;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{OnceLock, mpsc};
use std::time::{Duration, Instant};

use crate::command::Quoting;

/// What kind of shell it is, which decides how Kudari sets up its marks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    CommandPrompt,
    /// Windows PowerShell 5 and PowerShell 7.
    PowerShell,
    Wsl,
    /// A shell of Linux or macOS, of whatever name.
    Unix,
}

/// A shell that a new tab can start.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Shell {
    /// What the `Shell` setting names: `cmd`, `powershell`, `pwsh` or `wsl:` and the name of
    /// the distribution; on Linux and macOS the name of the program.
    pub id: String,
    pub name: String,
    pub program: PathBuf,
    pub arguments: Vec<String>,
    pub kind: Kind,
}

/// What a new terminal runs.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Launch {
    pub program: String,
    pub arguments: Vec<String>,
    /// Added to the environment of the shell.
    pub environment: Vec<(String, String)>,
    /// The secret that the shell integration of Kudari writes into its OSC 133 marks, so
    /// that the marks of programs and of the text they show do not count; see
    /// [`crate::marks::Scanner::new`].
    pub key: Option<String>,
    /// How the shell reads quoted paths.
    pub quoting: Quoting,
}

/// What the search for shells asks of the system.
pub trait System {
    /// A variable of the environment.
    fn variable(&self, name: &str) -> Option<String>;
    /// Whether a file lies there.
    fn is_file(&self, path: &Path) -> bool;
    /// What `/etc/shells` says.
    fn login_shells(&self) -> String;
    /// The output of `wsl.exe --list --quiet`.
    fn distributions(&self, wsl: &Path) -> Option<Vec<u8>>;
}

/// The shells of a computer, found once: those of Windows at once, the distributions of WSL
/// through `wsl.exe`, which takes seconds where its service has to start first.
pub struct Found {
    windows: OnceLock<Vec<Shell>>,
    wsl: OnceLock<Vec<Shell>>,
    all: OnceLock<Vec<Shell>>,
}

impl Found {
    #[must_use]
    pub const fn new() -> Self {
        Self {
            windows: OnceLock::new(),
            wsl: OnceLock::new(),
            all: OnceLock::new(),
        }
    }

    fn windows(&self, system: &dyn System) -> &[Shell] {
        self.windows.get_or_init(|| windows_shells(system))
    }

    /// All shells, which waits for the distributions of WSL, also where a thread of its own
    /// looks for them already.
    pub fn all(&self, system: &dyn System) -> &[Shell] {
        self.all.get_or_init(|| {
            let wsl = self.wsl.get_or_init(|| wsl_shells(system));
            [self.windows(system), wsl.as_slice()].concat()
        })
    }

    /// The shells a new terminal can start with the shell `chosen` for it and the `Shell`
    /// setting: without the distributions of WSL, unless it may start one of them or they are
    /// known already, so that the first terminal does not wait for `wsl.exe`.
    pub fn for_terminal(&self, system: &dyn System, chosen: Option<&str>, setting: &str) -> &[Shell] {
        let wsl = |id: &str| id.starts_with("wsl:");
        if chosen.is_some_and(wsl) || wsl(setting) || self.wsl.get().is_some() {
            self.all(system)
        } else {
            self.windows(system)
        }
    }

    /// Looks for the distributions of WSL on a thread of its own, to have them before a menu
    /// or a terminal asks.
    pub fn look_for_wsl(&'static self, system: &'static (dyn System + Sync)) {
        let _ = std::thread::Builder::new()
            .name("kudari-wsl".to_string())
            .spawn(move || {
                self.wsl.get_or_init(|| wsl_shells(system));
            });
    }
}

impl Default for Found {
    fn default() -> Self {
        Self::new()
    }
}

static FOUND: Found = Found::new();

/// Those of Linux or macOS, found once.
static FOUND_UNIX: OnceLock<Vec<Shell>> = OnceLock::new();

/// The shells on this computer, found once; the first call waits for `wsl.exe`.
pub fn installed() -> &'static [Shell] {
    if cfg!(windows) {
        FOUND.all(&Here)
    } else {
        FOUND_UNIX.get_or_init(|| unix_shells(&Here, cfg!(target_os = "macos")))
    }
}

/// The shells a new terminal can need; see [`Found::for_terminal`].
#[must_use]
pub fn for_terminal(chosen: Option<&str>, setting: &str) -> &'static [Shell] {
    if cfg!(windows) {
        FOUND.for_terminal(&Here, chosen, setting)
    } else if chosen.is_none() && setting.is_empty() {
        // The login shell, which needs no search.
        &[]
    } else {
        installed()
    }
}

/// Starts to look for the distributions of WSL, on Windows.
pub fn look_for_wsl() {
    if cfg!(windows) {
        FOUND.look_for_wsl(&Here);
    }
}

/// The real system.
struct Here;

impl System for Here {
    fn variable(&self, name: &str) -> Option<String> {
        std::env::var(name).ok().filter(|value| !value.is_empty())
    }

    fn is_file(&self, path: &Path) -> bool {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            // One that cannot run is no shell.
            std::fs::metadata(path).is_ok_and(|file| file.is_file() && file.permissions().mode() & 0o111 != 0)
        }
        #[cfg(not(unix))]
        path.is_file()
    }

    fn login_shells(&self) -> String {
        std::fs::read_to_string("/etc/shells").unwrap_or_default()
    }

    fn distributions(&self, wsl: &Path) -> Option<Vec<u8>> {
        let mut command = Command::new(wsl);
        command.args(["--list", "--quiet"]);
        // With WSL_UTF8=1, as scripts often set it, wsl.exe writes UTF-8 instead of UTF-16.
        command.env_remove("WSL_UTF8");
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            // CREATE_NO_WINDOW: no console window flashes up.
            command.creation_flags(0x0800_0000);
        }
        output_within(&mut command, WSL_TIMEOUT)
    }
}

/// How long `wsl.exe` may take to list the distributions. The first tab asks for the shells
/// in the thread of the window, and a WSL service that hangs, as it can after hibernation,
/// would freeze it; the list then has no distributions, and the other shells stay.
const WSL_TIMEOUT: Duration = Duration::from_secs(3);

/// The standard output of `command` if it ends successfully within `timeout`. Otherwise it
/// is killed, and there is none.
fn output_within(command: &mut Command, timeout: Duration) -> Option<Vec<u8>> {
    let deadline = Instant::now() + timeout;
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let (sender, receiver) = mpsc::channel();
    // A thread of its own reads, so that waiting can end; it ends when the pipe closes.
    let reading = child.stdout.take().and_then(|mut stdout| {
        std::thread::Builder::new()
            .name("kudari-shells".to_string())
            .spawn(move || {
                let mut output = Vec::new();
                let _ = stdout.read_to_end(&mut output);
                let _ = sender.send(output);
            })
            .ok()
    });
    let output = reading.and_then(|_| {
        receiver
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .ok()
    });
    let status = output.as_ref().and_then(|_| {
        loop {
            match child.try_wait() {
                Ok(Some(status)) => break Some(status),
                Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(5)),
                _ => break None,
            }
        }
    });
    if status.is_none() {
        let _ = child.kill();
        let _ = child.wait();
    }
    output.filter(|_| status.is_some_and(|status| status.success()))
}

/// The shells of Windows that `system` has, in the order a menu shows them.
#[must_use]
pub fn discover(system: &dyn System) -> Vec<Shell> {
    let mut shells = windows_shells(system);
    shells.extend(wsl_shells(system));
    shells
}

/// The folder `System32` of `system`.
fn system32(system: &dyn System) -> PathBuf {
    PathBuf::from(
        system
            .variable("SystemRoot")
            .unwrap_or_else(|| "C:\\Windows".to_string()),
    )
    .join("System32")
}

/// The shells of Windows itself, which only take a look at their files.
fn windows_shells(system: &dyn System) -> Vec<Shell> {
    let system32 = system32(system);
    let mut shells = Vec::new();
    let mut add = |id: &str, name: &str, program: PathBuf, kind: Kind| {
        if system.is_file(&program) {
            shells.push(Shell {
                id: id.to_string(),
                name: name.to_string(),
                program,
                arguments: Vec::new(),
                kind,
            });
        }
    };
    let pwsh = system
        .variable("ProgramFiles")
        .map(|programs| PathBuf::from(programs).join("PowerShell\\7\\pwsh.exe"))
        .filter(|program| system.is_file(program))
        .or_else(|| on_path(system, "pwsh.exe"));
    if let Some(pwsh) = pwsh {
        add("pwsh", "PowerShell 7", pwsh, Kind::PowerShell);
    }
    add(
        "powershell",
        "Windows PowerShell",
        system32.join("WindowsPowerShell\\v1.0\\powershell.exe"),
        Kind::PowerShell,
    );
    let cmd = system
        .variable("ComSpec")
        .map_or_else(|| system32.join("cmd.exe"), PathBuf::from);
    add("cmd", "Command Prompt", cmd, Kind::CommandPrompt);
    shells
}

/// The shells of Linux and macOS that people work in, by the names of their programs. Plain ones for
/// scripts, such as `sh` and `dash`, stay out; the `Command` setting takes any.
const UNIX: [(&str, &str); 7] = [
    ("bash", "Bash"),
    ("zsh", "Zsh"),
    ("fish", "fish"),
    ("nu", "Nushell"),
    ("pwsh", "PowerShell"),
    ("ksh", "KornShell"),
    ("tcsh", "tcsh"),
];

/// Those of [`UNIX`] that `system` has: from `PATH`, from `/etc/shells`, and where they usually are, as
/// Kudari may have started with less in its `PATH` than a shell has. On a `mac`, those of Homebrew come
/// first: the Finder leaves them out, and the ones of macOS are old.
fn unix_shells(system: &dyn System, mac: bool) -> Vec<Shell> {
    let path = system.variable("PATH").unwrap_or_default();
    let homebrew = ["/opt/homebrew/bin", "/usr/local/bin"].into_iter().filter(|_| mac);
    let folders: Vec<_> = homebrew.chain(path.split(':')).map(PathBuf::from).collect();
    let listed = system.login_shells();
    let listed: Vec<_> = listed.lines().map(|line| PathBuf::from(line.trim())).collect();
    let shell = |(id, name): (&str, &str)| {
        let on_path = folders.iter().map(|folder| folder.join(id));
        let in_list = listed.iter().filter(|program| program.ends_with(id)).cloned();
        let usual = ["/usr/local/bin", "/usr/bin", "/bin"].map(|folder| Path::new(folder).join(id));
        let program = on_path
            .chain(in_list)
            .chain(usual)
            .find(|program| program.has_root() && system.is_file(program))?;
        Some(Shell {
            id: id.to_string(),
            name: name.to_string(),
            program,
            // Terminals of macOS start login shells, which set up `PATH`.
            arguments: if mac { vec!["-l".to_string()] } else { Vec::new() },
            kind: Kind::Unix,
        })
    };
    UNIX.into_iter().filter_map(shell).collect()
}

/// The distributions of WSL that `system` has, which asks `wsl.exe`.
fn wsl_shells(system: &dyn System) -> Vec<Shell> {
    let wsl = system32(system).join("wsl.exe");
    if !system.is_file(&wsl) {
        return Vec::new();
    }
    let names = system
        .distributions(&wsl)
        .map_or_default(|output| distributions(&output));
    names
        .into_iter()
        .map(|name| Shell {
            id: format!("wsl:{name}"),
            arguments: vec!["--distribution".to_string(), name.clone()],
            name,
            program: wsl.clone(),
            kind: Kind::Wsl,
        })
        .collect()
}

/// A program in one of the directories of `PATH`.
fn on_path(system: &dyn System, program: &str) -> Option<PathBuf> {
    let path = system.variable("PATH")?;
    path.split(';')
        .filter(|directory| !directory.is_empty())
        .map(|directory| PathBuf::from(directory).join(program))
        .find(|candidate| system.is_file(candidate))
}

/// The names in the output of `wsl.exe --list --quiet`, which is UTF-16, or UTF-8 with
/// `WSL_UTF8=1`. The distributions of Docker Desktop are for its engine, not for people.
fn distributions(output: &[u8]) -> Vec<String> {
    // UTF-16 starts with its byte order mark, and the names in it have zero bytes, which
    // UTF-8 text never has.
    let text = if output.starts_with(&[0xff, 0xfe]) || output.contains(&0) {
        let units: Vec<u16> = output
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| u16::from_le_bytes(*pair))
            .collect();
        String::from_utf16_lossy(&units)
    } else {
        String::from_utf8_lossy(output).into_owned()
    };
    text.lines()
        .map(|line| {
            line.trim_matches(|character: char| {
                character.is_whitespace() || character == '\u{feff}' || character == '\0'
            })
        })
        .filter(|name| !name.is_empty() && !name.starts_with("docker-desktop"))
        .map(str::to_string)
        .collect()
}

/// The shell a new terminal starts without a choice on Windows: PowerShell 7, else Windows PowerShell,
/// else the Command Prompt. Elsewhere, that is the login shell, which is none of them.
#[must_use]
pub fn default_shell(shells: &[Shell]) -> Option<&Shell> {
    ["pwsh", "powershell", "cmd"]
        .iter()
        .find_map(|id| shells.iter().find(|shell| shell.id == *id && shell.kind != Kind::Unix))
}

/// What a new terminal runs: the shell chosen for the tab, else the `Command` setting if it has
/// one, which Kudari leaves as it is, else the shell of the `Shell` setting, else the
/// default shell. `None` leaves the choice to the PTY, which starts the login shell on Unix.
/// `prompt` is the `PROMPT` the Command Prompt would have otherwise.
#[must_use]
pub fn launch(
    command: &str,
    chosen: Option<&str>,
    setting: &str,
    integration: bool,
    shells: &[Shell],
    prompt: Option<&str>,
) -> Option<Launch> {
    let find = |id: &str| shells.iter().find(|shell| shell.id == id);
    let chosen = chosen.and_then(find);
    if chosen.is_none()
        && let Some(mut words) = crate::command::split_command(command)
    {
        let program = crate::command::expand_home(&words.remove(0));
        return Some(Launch {
            quoting: Quoting::of_program(&program),
            program,
            arguments: words,
            environment: Vec::new(),
            key: None,
        });
    }
    let shell = chosen.or_else(|| find(setting)).or_else(|| default_shell(shells))?;
    let mut launch = Launch {
        program: shell.program.to_string_lossy().into_owned(),
        arguments: shell.arguments.clone(),
        environment: Vec::new(),
        key: None,
        quoting: match shell.kind {
            Kind::CommandPrompt => Quoting::CommandPrompt,
            Kind::PowerShell => Quoting::PowerShell,
            Kind::Wsl => Quoting::Posix,
            Kind::Unix => Quoting::of_program(&shell.id),
        },
    };
    let key = if integration { new_key() } else { None };
    if let Some(key) = key {
        match shell.kind {
            Kind::CommandPrompt => {
                launch
                    .environment
                    .push(("PROMPT".to_string(), command_prompt(prompt.unwrap_or("$P$G"), &key)));
                launch.key = Some(key);
            }
            Kind::PowerShell => {
                launch.arguments.extend(
                    ["-NoLogo", "-NoExit", "-EncodedCommand"]
                        .map(str::to_string)
                        .into_iter()
                        .chain(std::iter::once(encoded_command(POWERSHELL))),
                );
                launch.environment.push((KEY_VARIABLE.to_string(), key.clone()));
                launch.key = Some(key);
            }
            Kind::Wsl | Kind::Unix => {}
        }
    }
    Some(launch)
}

/// Where PowerShell finds the key of its marks; the script takes it out of the environment,
/// so that the programs it starts do not see it.
const KEY_VARIABLE: &str = "KUDARI_MARK";

/// A new secret for the marks of a terminal: 128 random bits in hex. Without randomness,
/// the shell gets no marks, as without shell integration.
fn new_key() -> Option<String> {
    let mut bytes = [0; 16];
    getrandom::fill(&mut bytes).ok()?;
    let mut key = String::with_capacity(32);
    for byte in bytes {
        let _ = write!(key, "{byte:02x}");
    }
    Some(key)
}

/// The `PROMPT` of the Command Prompt around `prompt`, with the marks that Windows Terminal
/// documents: the end of the last command, the start of the prompt, the directory, and the
/// start of the command line, each signed with `key`. The Command Prompt cannot mark the
/// start of a command.
fn command_prompt(prompt: &str, key: &str) -> String {
    format!("$e]133;D;kudari={key}$e\\$e]133;A;kudari={key}$e\\$e]9;9;$P$e\\{prompt}$e]133;B;kudari={key}$e\\")
}

/// Wraps the prompt of the profile in the marks, and marks the start of a command when
/// Return still accepts the line. Every mark carries the key, which the script takes out of
/// the environment. In the vi mode of `PSReadLine`, keys of the command mode act instead of
/// going into the line, so the start of the command line goes unmarked there. Written for
/// Windows PowerShell 5 as well, which knows no `` `e ``.
const POWERSHELL: &str = r#"$global:KudariMark = "kudari=$env:KUDARI_MARK"
Remove-Item Env:KUDARI_MARK -ErrorAction Ignore
$global:KudariPrompt = $function:prompt
function global:prompt {
    $ok = $?
    $e = [char]27
    $key = $global:KudariMark
    $location = $executionContext.SessionState.Path.CurrentLocation
    $marks = "$e]133;D;$(if ($ok) { 0 } else { 1 });$key$e\$e]133;A;$key$e\"
    if ($location.Provider.Name -eq 'FileSystem') {
        $marks += "$e]9;9;`"$($location.ProviderPath)`"$e\"
    }
    $command = "$e]133;B;$key$e\"
    if ((Get-Module PSReadLine) -and (Get-PSReadLineOption).EditMode -eq 'Vi') {
        $command = ''
    }
    "$marks$(& $global:KudariPrompt)$command"
}
if ((Get-Module PSReadLine) -and ((Get-PSReadLineKeyHandler -Bound | Where-Object Key -eq 'Enter' | Select-Object -First 1).Function -eq 'AcceptLine')) {
    Set-PSReadLineKeyHandler -Chord Enter -ScriptBlock {
        [Microsoft.PowerShell.PSConsoleReadLine]::AcceptLine()
        [Console]::Write("$([char]27)]133;C;$($global:KudariMark)$([char]27)\")
    }
}
"#;

/// A script for `-EncodedCommand`: UTF-16 in Base64, so no quoting can break it.
fn encoded_command(script: &str) -> String {
    let bytes: Vec<u8> = script.encode_utf16().flat_map(u16::to_le_bytes).collect();
    base64(&bytes)
}

fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut text = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let byte = |index: usize| u32::from(chunk.get(index).copied().unwrap_or_default());
        let group = (byte(0) << 16) | (byte(1) << 8) | byte(2);
        for (position, shift) in [18, 12, 6, 0].into_iter().enumerate() {
            if position <= chunk.len() {
                let index = ((group >> shift) & 0x3f) as usize;
                text.push(char::from(ALPHABET.get(index).copied().unwrap_or(b'A')));
            } else {
                text.push('=');
            }
        }
    }
    text
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;

    #[cfg(unix)]
    fn shell(script: &str) -> Command {
        let mut command = Command::new("sh");
        command.args(["-c", script]);
        command
    }

    #[cfg(unix)]
    #[test]
    fn a_program_that_ends_in_time_gives_its_output() {
        let output = output_within(&mut shell("printf 'Ubuntu\\nDebian\\n'"), Duration::from_secs(10));
        assert_eq!(output.as_deref(), Some(&b"Ubuntu\nDebian\n"[..]));
        assert_eq!(output_within(&mut shell("exit 1"), Duration::from_secs(10)), None);
        assert_eq!(
            output_within(&mut Command::new("/nonexistent/wsl.exe"), Duration::from_secs(10)),
            None
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_program_that_hangs_is_given_up_and_killed() {
        // Hangs with and without output, like wsl.exe when its service does not answer.
        for script in ["sleep 30", "echo Ubuntu; sleep 30", "exec 1>&-; sleep 30"] {
            let started = Instant::now();
            assert_eq!(
                output_within(&mut shell(script), Duration::from_millis(300)),
                None,
                "{script}"
            );
            assert!(
                started.elapsed() < Duration::from_secs(5),
                "{script} took {:?}",
                started.elapsed()
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn the_program_that_hangs_does_not_stay_behind() {
        let marker = std::env::temp_dir().join(format!("kudari-shells-{}", std::process::id()));
        let _ = std::fs::remove_file(&marker);
        let script = format!("echo $$ > {}; sleep 30", marker.display());
        assert_eq!(output_within(&mut shell(&script), Duration::from_millis(300)), None);
        let pid = std::fs::read_to_string(&marker).unwrap();
        let _ = std::fs::remove_file(&marker);
        // Killed and reaped: the process is gone, not a zombie, which a signal would still reach.
        let pid: libc::pid_t = pid.trim().parse().unwrap();
        // SAFETY: signal 0 only asks whether the process is there.
        let there = unsafe { libc::kill(pid, 0) } == 0;
        assert!(!there, "process {pid} is still there");
    }

    #[cfg(windows)]
    #[test]
    fn a_program_that_hangs_is_given_up_on_windows() {
        let mut quick = Command::new("cmd");
        quick.args(["/C", "echo Ubuntu"]);
        assert_eq!(
            output_within(&mut quick, Duration::from_secs(10)).as_deref(),
            Some(&b"Ubuntu\r\n"[..])
        );
        // ping outlives the Command Prompt and keeps the pipe open, as helpers of wsl.exe can.
        let mut hanging = Command::new("cmd");
        hanging.args(["/C", "echo Ubuntu & ping -n 30 127.0.0.1 > NUL"]);
        let started = Instant::now();
        assert_eq!(output_within(&mut hanging, Duration::from_millis(500)), None);
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "took {:?}",
            started.elapsed()
        );
    }

    /// A Windows with the given files and variables.
    struct Fake {
        files: BTreeSet<String>,
        variables: Vec<(&'static str, &'static str)>,
        wsl: Option<Vec<u8>>,
    }

    impl System for Fake {
        fn variable(&self, name: &str) -> Option<String> {
            self.variables
                .iter()
                .find(|(key, _)| *key == name)
                .map(|(_, value)| (*value).to_string())
        }

        /// Paths joined on Linux have slashes; Windows reads both alike.
        fn is_file(&self, path: &Path) -> bool {
            self.files.contains(&windows_path(path))
        }

        fn login_shells(&self) -> String {
            String::new()
        }

        fn distributions(&self, _wsl: &Path) -> Option<Vec<u8>> {
            self.wsl.clone()
        }
    }

    fn windows_path(path: &Path) -> String {
        path.to_string_lossy().replace('/', "\\")
    }

    fn utf16(text: &str) -> Vec<u8> {
        text.encode_utf16().flat_map(u16::to_le_bytes).collect()
    }

    fn windows(files: &[&str]) -> Fake {
        Fake {
            files: files.iter().map(|file| (*file).to_string()).collect(),
            variables: vec![("SystemRoot", "C:\\Windows"), ("ProgramFiles", "C:\\Program Files")],
            wsl: Some(utf16("\u{feff}Ubuntu\r\ndocker-desktop\r\nDebian\r\n\0")),
        }
    }

    const ALL: [&str; 4] = [
        "C:\\Program Files\\PowerShell\\7\\pwsh.exe",
        "C:\\Windows\\System32\\WindowsPowerShell\\v1.0\\powershell.exe",
        "C:\\Windows\\System32\\cmd.exe",
        "C:\\Windows\\System32\\wsl.exe",
    ];

    fn ids(shells: &[Shell]) -> Vec<&str> {
        shells.iter().map(|shell| shell.id.as_str()).collect()
    }

    #[test]
    fn every_shell_of_windows_is_found() {
        let shells = discover(&windows(&ALL));
        assert_eq!(ids(&shells), ["pwsh", "powershell", "cmd", "wsl:Ubuntu", "wsl:Debian"]);
        let ubuntu = shells.iter().find(|shell| shell.id == "wsl:Ubuntu").unwrap();
        assert_eq!(ubuntu.arguments, ["--distribution", "Ubuntu"]);
        assert_eq!(ubuntu.name, "Ubuntu");
        assert_eq!(default_shell(&shells).unwrap().id, "pwsh");
    }

    #[test]
    fn missing_shells_are_left_out() {
        let shells = discover(&windows(&["C:\\Windows\\System32\\cmd.exe"]));
        assert_eq!(ids(&shells), ["cmd"]);
        assert_eq!(default_shell(&shells).unwrap().id, "cmd");
        assert!(discover(&windows(&[])).is_empty());
        assert_eq!(default_shell(&[]), None);
    }

    #[test]
    fn powershell_7_is_also_found_on_the_path_and_cmd_by_comspec() {
        let mut system = windows(&["D:\\Tools\\pwsh.exe", "D:\\cmd.exe"]);
        system.variables.push(("PATH", "C:\\nothing;;D:\\Tools"));
        system.variables.push(("ComSpec", "D:\\cmd.exe"));
        let shells = discover(&system);
        assert_eq!(ids(&shells), ["pwsh", "cmd"]);
        assert_eq!(windows_path(&shells.first().unwrap().program), "D:\\Tools\\pwsh.exe");
    }

    /// A Windows whose `wsl.exe` takes a while, as where its service starts first.
    struct Slow {
        windows: Fake,
        asked: std::sync::atomic::AtomicUsize,
    }

    impl System for Slow {
        fn variable(&self, name: &str) -> Option<String> {
            self.windows.variable(name)
        }

        fn is_file(&self, path: &Path) -> bool {
            self.windows.is_file(path)
        }

        fn login_shells(&self) -> String {
            String::new()
        }

        fn distributions(&self, wsl: &Path) -> Option<Vec<u8>> {
            self.asked.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            std::thread::sleep(Duration::from_millis(600));
            self.windows.distributions(wsl)
        }
    }

    fn slow() -> (&'static Slow, &'static Found) {
        let system = Slow {
            windows: windows(&ALL),
            asked: std::sync::atomic::AtomicUsize::new(0),
        };
        (Box::leak(Box::new(system)), Box::leak(Box::new(Found::new())))
    }

    fn asked(system: &Slow) -> usize {
        system.asked.load(std::sync::atomic::Ordering::Relaxed)
    }

    #[test]
    fn a_new_terminal_waits_for_wsl_only_where_it_may_start_a_distribution() {
        let (system, found) = slow();
        let started = Instant::now();
        // The default shell, or another one of Windows: no wait for wsl.exe.
        assert_eq!(ids(found.for_terminal(system, None, "")), ["pwsh", "powershell", "cmd"]);
        assert_eq!(
            ids(found.for_terminal(system, Some("cmd"), "pwsh")),
            ["pwsh", "powershell", "cmd"]
        );
        assert!(started.elapsed() < Duration::from_millis(300));
        assert_eq!(asked(system), 0);
        // A distribution, chosen for the tab or as the setting: it waits, and has them.
        assert!(ids(found.for_terminal(system, None, "wsl:Debian")).contains(&"wsl:Debian"));
        assert!(ids(found.for_terminal(system, Some("wsl:Ubuntu"), "")).contains(&"wsl:Ubuntu"));
        assert_eq!(asked(system), 1);
    }

    #[test]
    fn the_distributions_found_meanwhile_go_to_the_next_terminal() {
        let (system, found) = slow();
        found.look_for_wsl(system);
        let until = Instant::now() + Duration::from_secs(5);
        while found.wsl.get().is_none() && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(10));
        }
        // Known now: a terminal and a menu get them without asking again.
        assert!(ids(found.for_terminal(system, None, "")).contains(&"wsl:Ubuntu"));
        assert!(ids(found.all(system)).contains(&"wsl:Debian"));
        assert_eq!(asked(system), 1);
    }

    #[test]
    fn distributions_are_read_in_utf_8_as_well() {
        // wsl.exe with WSL_UTF8=1.
        assert_eq!(distributions(b"Ubuntu\r\nDebian\r\n"), ["Ubuntu", "Debian"]);
        assert_eq!(distributions(&utf16("Ubuntu\r\nDebian\r\n")), ["Ubuntu", "Debian"]);
        assert_eq!(distributions(&utf16("\u{feff}Ubuntu\r\n")), ["Ubuntu"]);
    }

    #[test]
    fn a_broken_wsl_lists_no_distributions() {
        let mut system = windows(&["C:\\Windows\\System32\\wsl.exe"]);
        system.wsl = None;
        assert!(discover(&system).is_empty());
        // Half a unit of UTF-16.
        assert!(distributions(&[0x00]).is_empty());
    }

    #[test]
    fn the_command_setting_comes_before_the_shell_and_stays_as_it_is() {
        let shells = discover(&windows(&ALL));
        let launch = launch("vim -n", None, "pwsh", true, &shells, None).unwrap();
        assert_eq!(launch.program, "vim");
        assert_eq!(launch.arguments, ["-n"]);
        assert!(launch.environment.is_empty());
    }

    #[test]
    fn each_shell_gets_its_quoting() {
        let shells = discover(&windows(&ALL));
        let quoting = |chosen| launch("", Some(chosen), "", false, &shells, None).unwrap().quoting;
        assert_eq!(quoting("cmd"), Quoting::CommandPrompt);
        assert_eq!(quoting("powershell"), Quoting::PowerShell);
        assert_eq!(quoting("pwsh"), Quoting::PowerShell);
        assert_eq!(quoting("wsl:Debian"), Quoting::Posix);
        let command = |command| launch(command, None, "", false, &shells, None).unwrap().quoting;
        assert_eq!(command("C:/Windows/System32/cmd.exe /k"), Quoting::CommandPrompt);
        assert_eq!(command("zsh -l"), Quoting::Posix);
    }

    #[test]
    fn a_tab_starts_its_shell_then_the_setting_then_the_default() {
        let shells = discover(&windows(&ALL));
        let program = |chosen, setting| launch("", chosen, setting, false, &shells, None).unwrap().program;
        assert!(program(Some("cmd"), "powershell").ends_with("cmd.exe"));
        assert!(program(None, "powershell").ends_with("powershell.exe"));
        assert!(program(Some("gone"), "gone").ends_with("pwsh.exe"));
        assert_eq!(launch("", None, "", true, &[], None), None);
    }

    #[test]
    fn the_command_prompt_marks_its_prompt() {
        let shells = discover(&windows(&ALL));
        let launch = launch("", Some("cmd"), "", true, &shells, Some("$N$G")).unwrap();
        let key = launch.key.clone().unwrap();
        assert_eq!(key.len(), 32);
        assert!(key.bytes().all(|byte| byte.is_ascii_hexdigit()));
        let signed = format!(";kudari={key}$e\\");
        assert_eq!(
            launch.environment,
            [(
                "PROMPT".to_string(),
                format!("$e]133;D{signed}$e]133;A{signed}$e]9;9;$P$e\\$N$G$e]133;B{signed}")
            )]
        );
        let plain = super::launch("", Some("cmd"), "", true, &shells, None).unwrap();
        assert!(plain.environment.first().unwrap().1.contains("$P$G$e]133;B"));
        assert_ne!(plain.key, launch.key, "every terminal has a key of its own");
        let off = super::launch("", Some("cmd"), "", false, &shells, None).unwrap();
        assert!(off.environment.is_empty());
        assert_eq!(off.key, None);
    }

    /// Windows PowerShell 5.1 has `PSReadLine` 2.0, which knows less than the one of
    /// PowerShell 7: the script must start in both without an error, and take over Enter.
    #[test]
    #[cfg(windows)]
    fn both_powershells_take_the_marks() {
        let script = format!(
            "$ProgressPreference = 'SilentlyContinue'\nImport-Module PSReadLine\n{POWERSHELL}\n\
             'enter: ' + (Get-PSReadLineKeyHandler -Bound | Where-Object Key -eq 'Enter' | Select-Object -First 1).Function\n"
        );
        let mut ran = 0;
        for shell in ["powershell.exe", "pwsh.exe"] {
            let Ok(output) = Command::new(shell)
                .args([
                    "-NoProfile",
                    "-NonInteractive",
                    "-EncodedCommand",
                    &encoded_command(&script),
                ])
                .output()
            else {
                // PowerShell 7 need not be installed.
                continue;
            };
            ran += 1;
            let (out, err) = (
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr),
            );
            assert!(!err.contains("Error") && !err.contains("Exception"), "{shell}: {err}");
            assert!(out.contains("enter: CustomAction"), "{shell}: {out} {err}");
        }
        assert!(ran > 0, "no PowerShell");
    }

    #[test]
    fn powershell_gets_its_marks_as_an_encoded_command() {
        let shells = discover(&windows(&ALL));
        for id in ["pwsh", "powershell"] {
            let launch = launch("", Some(id), "", true, &shells, None).unwrap();
            assert_eq!(
                launch.arguments.get(..3).unwrap(),
                ["-NoLogo", "-NoExit", "-EncodedCommand"]
            );
            assert_eq!(launch.arguments.get(3), Some(&encoded_command(POWERSHELL)));
            let key = launch.key.unwrap();
            assert_eq!(launch.environment, [(KEY_VARIABLE.to_string(), key)]);
        }
        let wsl = launch("", Some("wsl:Debian"), "", true, &shells, None).unwrap();
        assert_eq!(wsl.arguments, ["--distribution", "Debian"]);
        assert_eq!(wsl.key, None);
    }

    #[test]
    fn base64_follows_the_standard() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foo"), "Zm9v");
        assert_eq!(base64(b"foobar"), "Zm9vYmFy");
        // `dir` as PowerShell expects it.
        assert_eq!(encoded_command("dir"), "ZABpAHIA");
    }

    #[test]
    fn the_search_waits_until_a_shell_is_chosen() {
        if !cfg!(windows) {
            assert!(for_terminal(None, "").is_empty(), "the login shell needs none");
            assert_eq!(for_terminal(None, "zsh"), installed());
            assert_eq!(for_terminal(Some("zsh"), ""), installed());
        }
    }

    /// A Linux or macOS with these programs.
    struct Posix {
        programs: &'static [&'static str],
        path: &'static str,
        listed: &'static str,
    }

    impl System for Posix {
        fn variable(&self, name: &str) -> Option<String> {
            (name == "PATH").then(|| self.path.to_string())
        }

        fn is_file(&self, path: &Path) -> bool {
            self.programs.iter().any(|program| path == Path::new(program))
        }

        fn login_shells(&self) -> String {
            self.listed.to_string()
        }

        fn distributions(&self, _wsl: &Path) -> Option<Vec<u8>> {
            None
        }
    }

    fn programs(shells: &[Shell]) -> Vec<(&str, String)> {
        // Windows joins paths with its own mark.
        let shown = |shell: &Shell| shell.program.to_string_lossy().replace('\\', "/");
        shells.iter().map(|shell| (shell.id.as_str(), shown(shell))).collect()
    }

    #[test]
    fn linux_offers_the_shells_that_are_installed() {
        let linux = Posix {
            programs: &[
                "/usr/bin/bash",
                "/usr/bin/sh",
                "/bin/bash",
                "/opt/fish/bin/fish",
                "./zsh",
                "zsh",
            ],
            path: "/usr/bin::.",
            listed: "# Shells\n/bin/sh\n/bin/bash\n/opt/fish/bin/fish\n/bin/tcsh\n",
        };
        let found = unix_shells(&linux, false);
        let bash = ("bash", "/usr/bin/bash".to_string());
        assert_eq!(programs(&found), [bash, ("fish", "/opt/fish/bin/fish".to_string())]);
        assert!(found.iter().all(|shell| shell.arguments.is_empty()));
    }

    #[test]
    fn a_mac_offers_the_shells_of_homebrew_first() {
        let mac = Posix {
            programs: &["/bin/bash", "/bin/zsh", "/opt/homebrew/bin/bash"],
            path: "/usr/bin:/bin",
            listed: "/bin/bash\n/bin/zsh\n",
        };
        let found = unix_shells(&mac, true);
        let bash = ("bash", "/opt/homebrew/bin/bash".to_string());
        assert_eq!(programs(&found), [bash, ("zsh", "/bin/zsh".to_string())]);
        assert!(found.iter().all(|shell| shell.arguments == ["-l"]), "login shells");
    }

    #[test]
    fn linux_starts_the_login_shell_without_a_choice() {
        let linux = Posix {
            programs: &["/usr/bin/zsh", "/usr/bin/pwsh"],
            path: "/usr/bin",
            listed: "",
        };
        let found = unix_shells(&linux, false);
        let started = |command: &str, chosen: Option<&str>, setting: &str| {
            let launch = launch(command, chosen, setting, true, &found, None)?;
            // Only the shells of Windows get marks from Kudari.
            assert!(launch.key.is_none() && launch.environment.is_empty());
            Some((launch.program.replace('\\', "/"), launch.quoting))
        };
        let zsh = Some(("/usr/bin/zsh".to_string(), Quoting::Posix));
        assert_eq!(started("", None, ""), None);
        assert_eq!(started("", None, "gone"), None, "a shell that is not there any more");
        assert_eq!(started("", None, "zsh"), zsh);
        assert_eq!(started("", Some("zsh"), "pwsh"), zsh);
        assert_eq!(
            started("", None, "pwsh"),
            Some(("/usr/bin/pwsh".to_string(), Quoting::PowerShell))
        );
        // The command comes before the setting, but not before the shell chosen for one tab.
        assert_eq!(
            started("/bin/top", None, "zsh"),
            Some(("/bin/top".to_string(), Quoting::Posix))
        );
        assert_eq!(started("/bin/top", Some("zsh"), ""), zsh);
    }
}
