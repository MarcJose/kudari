// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! The connection between `kudari mcp` and a running Kudari for front ends without
//! D-Bus: a named pipe on Windows, a Unix socket elsewhere. [`serve`] answers the lines of
//! [`crate::remote`] and passes the requests to a [`Handler`]; [`connect`] opens the stream
//! for [`crate::remote::Remote`].
//!
//! Only the user may connect. On Windows, the pipe has a security descriptor that grants
//! access to the user alone and refuses clients on other computers; Kudari creates the
//! first instance of the name, so a program that took the name before fails the start
//! instead of listening. The client checks that the server runs as the same user before it
//! sends anything, and lets the server identify it but not act in its name. On Unix, the
//! socket lies in the runtime directory of the user, readable by the user alone, and both
//! sides check the user of the other one.
//!
//! One connection is one agent; the user is asked about each before it gets access. Scripts connect the
//! same way for each call, and are no agents.

use std::io::{self, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use crate::agent::{Error, Request};
use crate::mcp::Instance;
use crate::remote::{MAX_REQUEST, Order, Remote, decode_order, encode_reply, read_line};

#[cfg(unix)]
use unix as system;
#[cfg(windows)]
use windows as system;

/// The stream of one connection.
pub use system::Stream;

/// What a front end does with the agents that connect.
pub trait Handler: Send + Sync {
    /// A new agent connected. `process` is the id of its process, as far as the system
    /// tells it, for the question to the user.
    fn connected(&self, agent: &str, process: Option<u32>);

    /// A request of `agent`.
    ///
    /// # Errors
    /// What the core decided, as for D-Bus.
    fn request(&self, agent: &str, request: Request) -> Result<String, Error>;

    /// A script calls `method`. That takes no access of an agent, as on D-Bus.
    ///
    /// # Errors
    /// Why it did nothing.
    fn script(&self, method: &str, words: &[String]) -> Result<String, Error>;

    /// The connection of `agent` ended, and with it its access.
    fn gone(&self, agent: &str);
}

/// Where the Kudari of this user listens.
///
/// # Errors
/// What the system reports about the user.
pub fn address() -> io::Result<PathBuf> {
    system::address()
}

/// Listens at `address` and answers every connection on a thread of its own, until the
/// program ends.
///
/// # Errors
/// Another program listens there already, or the system refuses.
pub fn serve(address: &Path, handler: Arc<dyn Handler>) -> io::Result<()> {
    system::serve(address, handler)
}

/// Connects to the Kudari that listens at `address`.
///
/// # Errors
/// Nothing listens there, or a program of another user does.
pub fn connect(address: &Path) -> io::Result<Stream> {
    system::connect(address)
}

/// The running Kudari as `kudari mcp` reaches it: connected at the first call, and again
/// after the connection broke, as when Kudari started anew. Each connection is a new
/// agent, which the user is asked about again.
pub struct Client {
    address: PathBuf,
    /// What an agent hears while nothing listens.
    not_running: String,
    remote: Mutex<Option<Remote<Stream>>>,
}

impl Client {
    #[must_use]
    pub fn new(address: PathBuf, not_running: &str) -> Self {
        Self {
            address,
            not_running: not_running.to_string(),
            remote: Mutex::new(None),
        }
    }

    fn call<T>(&self, call: impl FnOnce(&Remote<Stream>) -> Result<T, String>) -> Result<T, String> {
        let mut remote = self.remote.lock().unwrap_or_else(PoisonError::into_inner);
        if remote.as_ref().is_none_or(Remote::is_broken) {
            *remote = Some(Remote::new(
                connect(&self.address).map_err(|_| self.not_running.clone())?,
            ));
        }
        let Some(connected) = remote.as_ref() else {
            return Err(self.not_running.clone());
        };
        call(connected)
    }
}

impl Instance for Client {
    fn terminals(&self) -> Result<String, String> {
        self.call(Remote::terminals)
    }

    fn read_terminal(&self, terminal: i32, lines: u32) -> Result<String, String> {
        self.call(|remote| remote.read_terminal(terminal, lines))
    }

    fn send_text(&self, terminal: i32, text: &str, execute: bool) -> Result<String, String> {
        self.call(|remote| remote.send_text(terminal, text, execute))
    }

    fn send_key(&self, terminal: i32, key: &str) -> Result<(), String> {
        self.call(|remote| remote.send_key(terminal, key))
    }

    fn open_session(&self, title: &str) -> Result<String, String> {
        self.call(|remote| remote.open_session(title))
    }

    fn close_session(&self, session: i32) -> Result<(), String> {
        self.call(|remote| remote.close_session(session))
    }
}

/// The most connections a server answers at once, each on a thread of its own. Agents keep
/// one each, so this is far more than they need.
const MAX_CONNECTIONS: usize = 16;

/// A place among the connections a server answers; the place frees when this drops.
struct Slot(Arc<AtomicUsize>);

impl Slot {
    /// A place among `open`, or `None` when all are taken: that connection is let go.
    fn take(open: &Arc<AtomicUsize>) -> Option<Self> {
        if open.fetch_add(1, Ordering::SeqCst) >= MAX_CONNECTIONS {
            open.fetch_sub(1, Ordering::SeqCst);
            return None;
        }
        Some(Self(Arc::clone(open)))
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

/// How long a server waits after it failed to take a connection, as when the process has
/// as many files open as allowed: without a pause, it would try again at once, and on.
const RETRY: std::time::Duration = std::time::Duration::from_millis(100);

/// A name for a new agent, unique while the program runs.
fn new_agent() -> String {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    format!("pipe:{}", NEXT.fetch_add(1, Ordering::Relaxed))
}

/// Answers the requests of one agent until its connection ends.
fn answer<S>(stream: &S, process: Option<u32>, handler: &dyn Handler)
where
    for<'a> &'a S: Read + Write,
{
    let agent = new_agent();
    handler.connected(&agent, process);
    let mut reader = BufReader::new(stream);
    let mut writer = stream;
    while let Ok(Some(line)) = read_line(&mut reader, MAX_REQUEST) {
        if line.is_empty() {
            continue;
        }
        let reply = match decode_order(&line) {
            Ok(Order::Agent(request)) => handler.request(&agent, request),
            Ok(Order::Script(method, words)) => handler.script(&method, &words),
            Err(message) => Err(Error::Invalid(message)),
        };
        if writeln!(writer, "{}", encode_reply(&reply))
            .and_then(|()| writer.flush())
            .is_err()
        {
            break;
        }
    }
    handler.gone(&agent);
}

/// The process that listens at the other side of a socket, if the system tells.
#[cfg(unix)]
#[must_use]
pub fn peer_process(stream: &std::os::unix::net::UnixStream) -> Option<u32> {
    unix::peer(stream)?.1
}

#[cfg(unix)]
mod unix {
    use std::io;
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::{FileTypeExt, PermissionsExt};
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::path::{Path, PathBuf};
    use std::sync::Arc;

    use std::sync::atomic::AtomicUsize;

    use super::{Handler, RETRY, Slot, answer};

    pub type Stream = UnixStream;

    #[allow(
        clippy::unnecessary_wraps,
        reason = "the same as on Windows, which asks for the user"
    )]
    pub fn address() -> io::Result<PathBuf> {
        let directory = std::env::var_os("XDG_RUNTIME_DIR")
            .map(PathBuf::from)
            .filter(|directory| directory.is_absolute())
            .unwrap_or_else(temporary);
        Ok(directory.join(format!("kudari-agents-{}.socket", own_user())))
    }

    /// The folder for temporary files that macOS gives each user. Kudari and an agent may have
    /// different ones in their environment, as in a shell of Nix.
    #[cfg(target_os = "macos")]
    fn temporary() -> PathBuf {
        use std::os::unix::ffi::OsStrExt;

        let mut path = [0_u8; libc::PATH_MAX as usize];
        // SAFETY: the buffer has the given length.
        let length = unsafe { libc::confstr(libc::_CS_DARWIN_USER_TEMP_DIR, path.as_mut_ptr().cast(), path.len()) };
        // It counts the zero at the end, and what did not fit.
        match length.checked_sub(1).and_then(|length| path.get(..length)) {
            Some(path) if !path.is_empty() => PathBuf::from(std::ffi::OsStr::from_bytes(path)),
            _ => std::env::temp_dir(),
        }
    }

    #[cfg(not(target_os = "macos"))]
    fn temporary() -> PathBuf {
        std::env::temp_dir()
    }

    fn own_user() -> u32 {
        // SAFETY: a plain system call without arguments.
        unsafe { libc::geteuid() }
    }

    pub fn serve(address: &Path, handler: Arc<dyn Handler>) -> io::Result<()> {
        if UnixStream::connect(address).is_ok() {
            return Err(io::Error::new(
                io::ErrorKind::AddrInUse,
                "another program listens there",
            ));
        }
        // A socket that nobody listens at is left from a Kudari that ended; anything else
        // stays, and binding fails.
        if std::fs::symlink_metadata(address).is_ok_and(|metadata| metadata.file_type().is_socket()) {
            std::fs::remove_file(address)?;
        }
        let listener = UnixListener::bind(address)?;
        std::fs::set_permissions(address, std::fs::Permissions::from_mode(0o600))?;
        std::thread::Builder::new()
            .name("agent socket".to_string())
            .spawn(move || {
                let open = Arc::new(AtomicUsize::new(0));
                for stream in listener.incoming() {
                    let Ok(stream) = stream else {
                        std::thread::sleep(RETRY);
                        continue;
                    };
                    let Some((user, process)) = peer(&stream) else {
                        continue;
                    };
                    if user != own_user() {
                        continue;
                    }
                    let Some(slot) = Slot::take(&open) else {
                        continue;
                    };
                    let handler = Arc::clone(&handler);
                    // Without a thread, the connection ends.
                    let _ = std::thread::Builder::new().name("agent".to_string()).spawn(move || {
                        let _slot = slot;
                        answer(&stream, process, &*handler);
                    });
                }
            })?;
        Ok(())
    }

    pub fn connect(address: &Path) -> io::Result<UnixStream> {
        let stream = UnixStream::connect(address)?;
        match peer(&stream) {
            Some((user, _)) if user == own_user() => Ok(stream),
            _ => Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "a program of another user listens there",
            )),
        }
    }

    /// The user and the process of the other side.
    #[cfg(any(target_os = "linux", target_os = "android"))]
    pub fn peer(stream: &UnixStream) -> Option<(u32, Option<u32>)> {
        let mut credentials = libc::ucred { pid: 0, uid: 0, gid: 0 };
        let mut length = size_of::<libc::ucred>() as libc::socklen_t;
        // SAFETY: the buffer is a `ucred` of the given length, for a socket that lives.
        let result = unsafe {
            libc::getsockopt(
                stream.as_raw_fd(),
                libc::SOL_SOCKET,
                libc::SO_PEERCRED,
                (&raw mut credentials).cast(),
                &raw mut length,
            )
        };
        (result == 0).then(|| {
            (
                credentials.uid,
                u32::try_from(credentials.pid).ok().filter(|&pid| pid != 0),
            )
        })
    }

    /// The user and the process of the other side.
    #[cfg(target_os = "macos")]
    pub fn peer(stream: &UnixStream) -> Option<(u32, Option<u32>)> {
        let (user, _) = peer_user(stream)?;
        let mut pid: libc::pid_t = 0;
        let mut length = size_of::<libc::pid_t>() as libc::socklen_t;
        // SAFETY: the buffer is a process id of the given length, for a socket that lives.
        let result = unsafe {
            libc::getsockopt(
                stream.as_raw_fd(),
                libc::SOL_LOCAL,
                libc::LOCAL_PEERPID,
                (&raw mut pid).cast(),
                &raw mut length,
            )
        };
        let pid = (result == 0)
            .then(|| u32::try_from(pid).ok().filter(|&pid| pid != 0))
            .flatten();
        Some((user, pid))
    }

    /// The user of the other side; these systems tell no process this way.
    #[cfg(not(any(target_os = "linux", target_os = "android", target_os = "macos")))]
    pub fn peer(stream: &UnixStream) -> Option<(u32, Option<u32>)> {
        Some((peer_user(stream)?.0, None))
    }

    /// The user and the group of the other side.
    #[cfg(not(any(target_os = "linux", target_os = "android")))]
    fn peer_user(stream: &UnixStream) -> Option<(u32, u32)> {
        let mut user = 0;
        let mut group = 0;
        // SAFETY: plain out parameters, for a socket that lives.
        let result = unsafe { libc::getpeereid(stream.as_raw_fd(), &raw mut user, &raw mut group) };
        (result == 0).then_some((user, group))
    }
}

#[cfg(windows)]
mod windows {
    use std::fs::File;
    use std::io;
    use std::os::windows::ffi::OsStrExt;
    use std::os::windows::io::{AsRawHandle, FromRawHandle};
    use std::path::{Path, PathBuf};
    use std::sync::Arc;

    use windows_sys::Win32::Foundation::{
        CloseHandle, ERROR_PIPE_BUSY, ERROR_PIPE_CONNECTED, GENERIC_READ, GENERIC_WRITE, HANDLE, INVALID_HANDLE_VALUE,
        LocalFree,
    };
    use windows_sys::Win32::Security::Authorization::{
        ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, GetSecurityInfo, SDDL_REVISION_1,
        SE_KERNEL_OBJECT,
    };
    use windows_sys::Win32::Security::{
        EqualSid, GetSidSubAuthority, GetSidSubAuthorityCount, GetTokenInformation, OWNER_SECURITY_INFORMATION,
        PSECURITY_DESCRIPTOR, PSID, SECURITY_ATTRIBUTES, TOKEN_MANDATORY_LABEL, TOKEN_QUERY, TOKEN_USER,
        TokenIntegrityLevel, TokenUser,
    };
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, FILE_FLAG_FIRST_PIPE_INSTANCE, OPEN_EXISTING, PIPE_ACCESS_DUPLEX, SECURITY_IDENTIFICATION,
        SECURITY_SQOS_PRESENT,
    };
    use windows_sys::Win32::System::Pipes::{
        ConnectNamedPipe, CreateNamedPipeW, GetNamedPipeClientProcessId, GetNamedPipeServerProcessId,
        PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_UNLIMITED_INSTANCES, PIPE_WAIT,
        WaitNamedPipeW,
    };
    use windows_sys::Win32::System::Threading::{
        GetCurrentProcess, OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION,
    };

    use std::sync::atomic::AtomicUsize;

    use super::{Handler, RETRY, Slot, answer};

    pub type Stream = File;

    /// The size of the buffers of the pipe in each direction.
    const BUFFER: u32 = 64 * 1024;

    pub fn address() -> io::Result<PathBuf> {
        Ok(PathBuf::from(format!(
            r"\\.\pipe\kudari-agents-{}",
            sid_text(&own_user()?)?
        )))
    }

    /// The integrity level of the programs of a user who is not an administrator, or of an
    /// administrator without elevation.
    const MEDIUM: u32 = 0x2000;

    pub fn serve(address: &Path, handler: Arc<dyn Handler>) -> io::Result<()> {
        let own = own_integrity()?;
        serve_with(address, handler, (own > MEDIUM).then_some(own), own)
    }

    /// [`serve`] with the pipe labelled with the integrity level `label`, which keeps
    /// programs below it from opening it, and connections from programs below `least`
    /// closed. An elevated Kudari takes no agents without elevation: they could type into
    /// terminals with the rights of an administrator.
    pub(super) fn serve_with(
        address: &Path,
        handler: Arc<dyn Handler>,
        label: Option<u32>,
        least: u32,
    ) -> io::Result<()> {
        let name = wide(address);
        let descriptor = Descriptor::for_user(&own_user()?, label)?;
        let mut pipe = instance(&name, &descriptor, true)?;
        std::thread::Builder::new()
            .name("agent pipe".to_string())
            .spawn(move || {
                let open = Arc::new(AtomicUsize::new(0));
                loop {
                    // SAFETY: a pipe that lives, without overlapped I/O.
                    let connected = unsafe { ConnectNamedPipe(pipe.as_raw_handle(), std::ptr::null_mut()) } != 0
                        || io::Error::last_os_error().raw_os_error() == Some(ERROR_PIPE_CONNECTED as i32);
                    // The next instance exists before this one goes, so that the name
                    // never becomes free for another program.
                    // Windows can fail to make it for a moment; ending here would end the
                    // access of agents until Kudari starts again.
                    let next = loop {
                        match instance(&name, &descriptor, false) {
                            Ok(next) => break next,
                            Err(_) => std::thread::sleep(RETRY),
                        }
                    };
                    let current = std::mem::replace(&mut pipe, next);
                    if !connected {
                        continue;
                    }
                    let mut process = 0;
                    // SAFETY: a connected pipe and a plain out parameter.
                    let known = unsafe { GetNamedPipeClientProcessId(current.as_raw_handle(), &raw mut process) } != 0;
                    let process = known.then_some(process);
                    // The second guard behind the label: a client whose level is lower, or
                    // cannot be read, is let go.
                    if !process.is_some_and(|process| integrity_of(process).is_ok_and(|level| level >= least)) {
                        continue;
                    }
                    let Some(slot) = Slot::take(&open) else {
                        continue;
                    };
                    let handler = Arc::clone(&handler);
                    // Without a thread, the connection ends.
                    let _ = std::thread::Builder::new().name("agent".to_string()).spawn(move || {
                        let _slot = slot;
                        answer(&current, process, &*handler);
                    });
                }
            })?;
        Ok(())
    }

    /// A new instance of the pipe `name`; the first one must be the first of its name.
    fn instance(name: &[u16], descriptor: &Descriptor, first: bool) -> io::Result<File> {
        let attributes = SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: descriptor.0,
            bInheritHandle: 0,
        };
        let mode = PIPE_ACCESS_DUPLEX | if first { FILE_FLAG_FIRST_PIPE_INSTANCE } else { 0 };
        // SAFETY: a name that ends in zero, and attributes that live for the call.
        let handle = unsafe {
            CreateNamedPipeW(
                name.as_ptr(),
                mode,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                PIPE_UNLIMITED_INSTANCES,
                BUFFER,
                BUFFER,
                0,
                &raw const attributes,
            )
        };
        if handle == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: a new handle that nothing else owns.
        Ok(unsafe { File::from_raw_handle(handle) })
    }

    pub fn connect(address: &Path) -> io::Result<File> {
        let name = wide(address);
        for _ in 0..10 {
            // SAFETY: a name that ends in zero. The server may identify the client, but
            // not act as it.
            let handle = unsafe {
                CreateFileW(
                    name.as_ptr(),
                    GENERIC_READ | GENERIC_WRITE,
                    0,
                    std::ptr::null(),
                    OPEN_EXISTING,
                    SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION,
                    std::ptr::null_mut(),
                )
            };
            if handle != INVALID_HANDLE_VALUE {
                // SAFETY: a new handle that nothing else owns.
                let file = unsafe { File::from_raw_handle(handle) };
                check_server(&file)?;
                return Ok(file);
            }
            let error = io::Error::last_os_error();
            if error.raw_os_error() != Some(ERROR_PIPE_BUSY as i32) {
                return Err(error);
            }
            // SAFETY: a name that ends in zero.
            unsafe { WaitNamedPipeW(name.as_ptr(), 1000) };
        }
        Err(io::Error::new(io::ErrorKind::TimedOut, "Kudari is busy"))
    }

    /// Fails unless the pipe belongs to this user and its server runs as this user. The
    /// owner hangs on the pipe itself; the process of the server goes by an id, which another
    /// process can have by the time it is looked at.
    fn check_server(pipe: &File) -> io::Result<()> {
        let own = own_user()?;
        let other = || {
            io::Error::new(
                io::ErrorKind::PermissionDenied,
                "a program of another user listens there",
            )
        };
        if !owned_by(pipe, sid(&own))? {
            return Err(other());
        }
        let mut process = 0;
        // SAFETY: a connected pipe and a plain out parameter.
        if unsafe { GetNamedPipeServerProcessId(pipe.as_raw_handle(), &raw mut process) } == 0 {
            return Err(io::Error::last_os_error());
        }
        let server = user_of(process)?;
        // SAFETY: both buffers hold a `TOKEN_USER` with a valid SID.
        if unsafe { EqualSid(sid(&server), sid(&own)) } == 0 {
            return Err(other());
        }
        Ok(())
    }

    /// Whether `user` owns the object behind `handle`. Only a program with the right to
    /// restore files can give an object another owner than its own user.
    fn owned_by(handle: &File, user: PSID) -> io::Result<bool> {
        let mut owner = std::ptr::null_mut();
        let mut descriptor = std::ptr::null_mut();
        // SAFETY: a handle with the right to read its security, and out parameters; the
        // owner lies in the descriptor, which Windows allocated and which is freed after.
        unsafe {
            let error = GetSecurityInfo(
                handle.as_raw_handle(),
                SE_KERNEL_OBJECT,
                OWNER_SECURITY_INFORMATION,
                &raw mut owner,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                &raw mut descriptor,
            );
            if error != 0 {
                return Err(io::Error::from_raw_os_error(error as i32));
            }
            let equal = !owner.is_null() && EqualSid(owner, user) != 0;
            LocalFree(descriptor);
            Ok(equal)
        }
    }

    /// The name with a zero at the end.
    fn wide(path: &Path) -> Vec<u16> {
        path.as_os_str().encode_wide().chain(std::iter::once(0)).collect()
    }

    /// A `TOKEN_USER` with the SID after it, aligned for the pointers in it.
    type User = Vec<u64>;

    fn own_user() -> io::Result<User> {
        // SAFETY: the pseudo handle of this process needs no closing.
        token_user(unsafe { GetCurrentProcess() })
    }

    fn user_of(process: u32) -> io::Result<User> {
        // SAFETY: plain system calls on a handle that is checked and closed again.
        unsafe {
            let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, process);
            if handle.is_null() {
                return Err(io::Error::last_os_error());
            }
            let user = token_user(handle);
            CloseHandle(handle);
            user
        }
    }

    fn token_user(process: HANDLE) -> io::Result<User> {
        // SAFETY: plain system calls; the buffer holds the size that Windows asked for, and
        // the token is closed again.
        unsafe {
            let mut token = std::ptr::null_mut();
            if OpenProcessToken(process, TOKEN_QUERY, &raw mut token) == 0 {
                return Err(io::Error::last_os_error());
            }
            let mut size = 0;
            GetTokenInformation(token, TokenUser, std::ptr::null_mut(), 0, &raw mut size);
            let mut user: User = vec![0; (size as usize).div_ceil(size_of::<u64>()).max(1)];
            let result = GetTokenInformation(token, TokenUser, user.as_mut_ptr().cast(), size, &raw mut size);
            let error = io::Error::last_os_error();
            CloseHandle(token);
            if result == 0 {
                return Err(error);
            }
            Ok(user)
        }
    }

    /// The integrity level of this process.
    pub(super) fn own_integrity() -> io::Result<u32> {
        // SAFETY: the pseudo handle of this process needs no closing.
        integrity(unsafe { GetCurrentProcess() })
    }

    /// The integrity level of process `id`.
    fn integrity_of(id: u32) -> io::Result<u32> {
        // SAFETY: plain system calls on a handle that is checked and closed again.
        unsafe {
            let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, id);
            if handle.is_null() {
                return Err(io::Error::last_os_error());
            }
            let level = integrity(handle);
            CloseHandle(handle);
            level
        }
    }

    /// The integrity level of a process: the last part of the SID of its mandatory label,
    /// such as `0x2000` for medium and `0x3000` for high.
    fn integrity(process: HANDLE) -> io::Result<u32> {
        // SAFETY: plain system calls; the buffer holds the size that Windows asked for and
        // is aligned for the label, and the token is closed again.
        unsafe {
            let mut token = std::ptr::null_mut();
            if OpenProcessToken(process, TOKEN_QUERY, &raw mut token) == 0 {
                return Err(io::Error::last_os_error());
            }
            let mut size = 0;
            GetTokenInformation(token, TokenIntegrityLevel, std::ptr::null_mut(), 0, &raw mut size);
            let mut label: Vec<u64> = vec![0; (size as usize).div_ceil(size_of::<u64>()).max(1)];
            let result = GetTokenInformation(
                token,
                TokenIntegrityLevel,
                label.as_mut_ptr().cast(),
                size,
                &raw mut size,
            );
            let error = io::Error::last_os_error();
            CloseHandle(token);
            if result == 0 {
                return Err(error);
            }
            let sid = (*label.as_ptr().cast::<TOKEN_MANDATORY_LABEL>()).Label.Sid;
            let parts = u32::from(*GetSidSubAuthorityCount(sid));
            Ok(*GetSidSubAuthority(sid, parts.saturating_sub(1)))
        }
    }

    /// The SID in a [`User`], valid while the buffer lives.
    fn sid(user: &User) -> PSID {
        // SAFETY: the buffer starts with a `TOKEN_USER`, aligned for it.
        unsafe { (*user.as_ptr().cast::<TOKEN_USER>()).User.Sid }
    }

    /// The SID as text, such as `S-1-5-21-…`.
    fn sid_text(user: &User) -> io::Result<String> {
        // SAFETY: a valid SID; Windows allocates the text, which is freed again.
        unsafe {
            let mut text = std::ptr::null_mut();
            if ConvertSidToStringSidW(sid(user), &raw mut text) == 0 {
                return Err(io::Error::last_os_error());
            }
            let mut length = 0;
            while *text.add(length) != 0 {
                length += 1;
            }
            let result = String::from_utf16_lossy(std::slice::from_raw_parts(text, length));
            LocalFree(text.cast());
            Ok(result)
        }
    }

    /// A security descriptor that Windows allocated.
    struct Descriptor(PSECURITY_DESCRIPTOR);

    // SAFETY: the descriptor is only read once made, and freed once.
    unsafe impl Send for Descriptor {}

    impl Descriptor {
        /// Full access for `user` alone, and nothing inherited. With `label`, the integrity
        /// level of the pipe: programs below it can neither write to it nor read from it.
        /// `user` owns it, also where an elevated program would give it to the administrators,
        /// so that clients can check the owner.
        fn for_user(user: &User, label: Option<u32>) -> io::Result<Self> {
            let label = label.map_or_else(String::new, |level| format!("S:(ML;;NWNR;;;S-1-16-{level})"));
            let user = sid_text(user)?;
            Self::from_text(&format!("O:{user}D:P(A;;GA;;;{user}){label}"))
        }

        /// The descriptor that `text` writes in the language of security descriptors.
        fn from_text(text: &str) -> io::Result<Self> {
            let text: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
            let mut descriptor = std::ptr::null_mut();
            // SAFETY: a text that ends in zero and a plain out parameter.
            let result = unsafe {
                ConvertStringSecurityDescriptorToSecurityDescriptorW(
                    text.as_ptr(),
                    SDDL_REVISION_1,
                    &raw mut descriptor,
                    std::ptr::null_mut(),
                )
            };
            if result == 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(Self(descriptor))
        }
    }

    impl Drop for Descriptor {
        fn drop(&mut self) {
            // SAFETY: Windows allocated it with `LocalAlloc`, and nothing uses it any more.
            unsafe { LocalFree(self.0) };
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn a_pipe_that_another_owns_is_refused() {
            // Only an elevated program may give its objects to the administrators.
            if own_integrity().unwrap() < 0x3000 {
                eprintln!("skipped: not elevated");
                return;
            }
            let address = PathBuf::from(format!(r"\\.\pipe\kudari-test-owner-{}", std::process::id()));
            let user = sid_text(&own_user().unwrap()).unwrap();
            // The server runs as this user, but the pipe belongs to the administrators.
            let descriptor = Descriptor::from_text(&format!("O:BAD:P(A;;GA;;;{user})")).unwrap();
            let _pipe = instance(&wide(&address), &descriptor, true).unwrap();
            let refused = connect(&address).unwrap_err();
            assert_eq!(refused.kind(), io::ErrorKind::PermissionDenied, "{refused}");
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io::BufRead;
    use std::sync::Mutex;
    use std::time::{Duration, Instant};

    use super::*;
    use crate::remote::decode_reply;

    /// Remembers what happened, and answers the list of terminals.
    #[derive(Default)]
    struct Recorder {
        events: Mutex<Vec<String>>,
    }

    impl Recorder {
        fn events(&self) -> Vec<String> {
            self.events.lock().unwrap().clone()
        }

        /// Waits until `count` events happened.
        fn wait_for(&self, count: usize) -> Vec<String> {
            let start = Instant::now();
            while self.events().len() < count && start.elapsed() < Duration::from_secs(10) {
                std::thread::sleep(Duration::from_millis(10));
            }
            self.events()
        }
    }

    impl Handler for Recorder {
        fn connected(&self, agent: &str, process: Option<u32>) {
            let own = process == Some(std::process::id());
            self.events.lock().unwrap().push(format!("connected {agent} own={own}"));
        }

        fn request(&self, agent: &str, request: Request) -> Result<String, Error> {
            self.events.lock().unwrap().push(format!("request {agent}"));
            match request {
                Request::Terminals => Ok("[]".to_string()),
                _ => Err(Error::Denied("Not here.".to_string())),
            }
        }

        fn script(&self, method: &str, words: &[String]) -> Result<String, Error> {
            Ok(format!("{method} {}", words.join(" ")))
        }

        fn gone(&self, agent: &str) {
            self.events.lock().unwrap().push(format!("gone {agent}"));
        }
    }

    /// An address of its own for each test, whose socket goes at the end.
    struct TestAddress(PathBuf);

    impl std::ops::Deref for TestAddress {
        type Target = Path;

        fn deref(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TestAddress {
        fn drop(&mut self) {
            if cfg!(unix) {
                let _ = std::fs::remove_file(&self.0);
            }
        }
    }

    fn test_address(name: &str) -> TestAddress {
        let unique = format!("kudari-test-{}-{name}", std::process::id());
        TestAddress(if cfg!(windows) {
            PathBuf::from(format!(r"\\.\pipe\{unique}"))
        } else {
            std::env::temp_dir().join(format!("{unique}.socket"))
        })
    }

    /// Whether the system names the process of a client.
    const NAMES_THE_PROCESS: bool = cfg!(any(
        windows,
        target_os = "linux",
        target_os = "android",
        target_os = "macos"
    ));

    #[test]
    fn an_agent_talks_to_the_handler_until_it_goes() {
        let address = test_address("roundtrip");
        let recorder = Arc::new(Recorder::default());
        serve(&address, Arc::clone(&recorder) as Arc<dyn Handler>).unwrap();
        let remote = Remote::new(connect(&address).unwrap());
        assert_eq!(remote.terminals(), Ok("[]".to_string()));
        assert_eq!(remote.send_text(1, "ls", false), Err("Not here.".to_string()));
        drop(remote);
        let events = recorder.wait_for(4);
        let agent = events
            .first()
            .and_then(|event| event.split(' ').nth(1))
            .unwrap()
            .to_string();
        assert_eq!(
            events,
            [
                format!("connected {agent} own={NAMES_THE_PROCESS}"),
                format!("request {agent}"),
                format!("request {agent}"),
                format!("gone {agent}"),
            ]
        );
    }

    #[test]
    fn a_script_gets_its_answer() {
        let address = test_address("script");
        serve(&address, Arc::new(Recorder::default())).unwrap();
        let words = ["1".to_string(), "build".to_string()];
        let answer = crate::remote::call(connect(&address).unwrap(), "setTabTitle", &words);
        assert_eq!(answer, Ok("setTabTitle 1 build".to_string()));
    }

    #[test]
    fn every_connection_is_an_agent_of_its_own() {
        let address = test_address("agents");
        let recorder = Arc::new(Recorder::default());
        serve(&address, Arc::clone(&recorder) as Arc<dyn Handler>).unwrap();
        let first = connect(&address).unwrap();
        let second = connect(&address).unwrap();
        let events = recorder.wait_for(2);
        assert_eq!(events.len(), 2);
        assert_ne!(events.first(), events.get(1));
        drop((first, second));
        assert_eq!(recorder.wait_for(4).len(), 4);
    }

    #[test]
    fn a_place_among_the_connections_frees_when_it_ends() {
        let open = Arc::new(AtomicUsize::new(0));
        let mut taken: Vec<Slot> = (0..MAX_CONNECTIONS).map(|_| Slot::take(&open).unwrap()).collect();
        assert!(Slot::take(&open).is_none(), "all taken");
        taken.pop();
        assert!(Slot::take(&open).is_some(), "one freed");
    }

    #[test]
    fn a_server_answers_no_more_connections_at_once_than_allowed() {
        let address = test_address("many");
        let recorder = Arc::new(Recorder::default());
        serve(&address, Arc::clone(&recorder) as Arc<dyn Handler>).unwrap();
        let mut held: Vec<_> = (0..MAX_CONNECTIONS).map(|_| connect(&address).unwrap()).collect();
        assert_eq!(recorder.wait_for(MAX_CONNECTIONS).len(), MAX_CONNECTIONS);
        // One more is let go: it reads the end of the stream, or an error, but no answer.
        let extra = connect(&address).unwrap();
        let (sender, receiver) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut byte = [0];
            let _ = sender.send((&extra).read(&mut byte).unwrap_or(0));
        });
        assert_eq!(receiver.recv_timeout(Duration::from_secs(10)), Ok(0), "let go");
        assert_eq!(recorder.events().len(), MAX_CONNECTIONS);
        // When one ends, the next is answered again.
        held.pop();
        assert_eq!(recorder.wait_for(MAX_CONNECTIONS + 1).len(), MAX_CONNECTIONS + 1);
        // Its place frees just after the server told of its end, so the first try can be too early.
        let end = Instant::now() + Duration::from_secs(10);
        while recorder.events().len() < MAX_CONNECTIONS + 2 && Instant::now() < end {
            held.push(connect(&address).unwrap());
            std::thread::sleep(Duration::from_millis(50));
        }
        assert_eq!(recorder.events().len(), MAX_CONNECTIONS + 2);
    }

    #[test]
    fn a_line_that_is_no_request_is_answered_as_invalid() {
        let address = test_address("invalid");
        serve(&address, Arc::new(Recorder::default())).unwrap();
        let stream = connect(&address).unwrap();
        let mut writer = &stream;
        writer.write_all(b"\n{\"method\":\"dance\"}\n").unwrap();
        let mut line = String::new();
        BufReader::new(&stream).read_line(&mut line).unwrap();
        assert_eq!(
            decode_reply(&line),
            Ok(Err(Error::Invalid("The request names no known method.".to_string())))
        );
    }

    /// Runs `work` on this thread with the integrity level of programs without elevation.
    #[cfg(windows)]
    fn without_elevation<T>(work: impl FnOnce() -> T) -> T {
        use windows_sys::Win32::Foundation::CloseHandle;
        use windows_sys::Win32::Security::Authorization::ConvertStringSidToSidW;
        use windows_sys::Win32::Security::{
            DuplicateTokenEx, GetLengthSid, RevertToSelf, SID_AND_ATTRIBUTES, SecurityImpersonation,
            SetTokenInformation, TOKEN_ADJUST_DEFAULT, TOKEN_DUPLICATE, TOKEN_IMPERSONATE, TOKEN_MANDATORY_LABEL,
            TOKEN_QUERY, TokenImpersonation, TokenIntegrityLevel,
        };
        use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken, SetThreadToken};
        // The attribute of an integrity level among the groups of a token (`winnt.h`).
        const SE_GROUP_INTEGRITY: u32 = 0x20;

        // SAFETY: plain system calls; the token is closed again, and the SID that Windows
        // allocated lives until the label is set.
        unsafe {
            let mut own = std::ptr::null_mut();
            let access = TOKEN_DUPLICATE | TOKEN_QUERY | TOKEN_ADJUST_DEFAULT | TOKEN_IMPERSONATE;
            assert_ne!(OpenProcessToken(GetCurrentProcess(), access, &raw mut own), 0);
            let mut lowered = std::ptr::null_mut();
            let duplicated = DuplicateTokenEx(
                own,
                0,
                std::ptr::null(),
                SecurityImpersonation,
                TokenImpersonation,
                &raw mut lowered,
            );
            CloseHandle(own);
            assert_ne!(duplicated, 0);
            let medium: Vec<u16> = "S-1-16-8192".encode_utf16().chain(std::iter::once(0)).collect();
            let mut sid = std::ptr::null_mut();
            assert_ne!(ConvertStringSidToSidW(medium.as_ptr(), &raw mut sid), 0);
            let label = TOKEN_MANDATORY_LABEL {
                Label: SID_AND_ATTRIBUTES {
                    Sid: sid,
                    Attributes: SE_GROUP_INTEGRITY,
                },
            };
            let size = size_of::<TOKEN_MANDATORY_LABEL>() as u32 + GetLengthSid(sid);
            assert_ne!(
                SetTokenInformation(lowered, TokenIntegrityLevel, (&raw const label).cast(), size),
                0
            );
            windows_sys::Win32::Foundation::LocalFree(sid);
            assert_ne!(SetThreadToken(std::ptr::null(), lowered), 0);
            let result = work();
            RevertToSelf();
            CloseHandle(lowered);
            result
        }
    }

    /// An elevated Kudari labels its pipe with its level, and agents without elevation cannot
    /// open it: they could type into terminals with the rights of an administrator. Without
    /// elevation, there is nothing to check.
    #[test]
    #[cfg(windows)]
    fn a_program_without_elevation_cannot_open_the_pipe_of_an_elevated_kudari() {
        let own = windows::own_integrity().unwrap();
        if own <= 0x2000 {
            return;
        }
        let address = test_address("elevated");
        windows::serve_with(&address, Arc::new(Recorder::default()), Some(own), own).unwrap();
        let refused = without_elevation(|| connect(&address)).unwrap_err();
        assert_eq!(refused.raw_os_error(), Some(5), "access denied: {refused}");
        // An agent with elevation gets in.
        assert!(connect(&address).is_ok());
    }

    /// The second guard: a program below the level that gets through is let go unheard.
    #[test]
    #[cfg(windows)]
    fn a_program_below_the_level_of_kudari_is_let_go() {
        let address = test_address("let-go");
        let recorder = Arc::new(Recorder::default());
        let above = windows::own_integrity().unwrap() + 0x1000;
        windows::serve_with(&address, Arc::clone(&recorder) as Arc<dyn Handler>, None, above).unwrap();
        let mut stream = connect(&address).unwrap();
        // An agent that is let in waits for requests, and the read would not end.
        let (sender, receiver) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut reply = Vec::new();
            let _ = std::io::Read::read_to_end(&mut stream, &mut reply);
            let _ = sender.send(reply);
        });
        let reply = receiver.recv_timeout(Duration::from_secs(5));
        assert_eq!(reply, Ok(Vec::new()), "the connection stayed open");
        std::thread::sleep(Duration::from_millis(200));
        assert!(recorder.events().is_empty(), "{:?}", recorder.events());
    }

    #[test]
    fn a_second_server_cannot_take_the_address() {
        let address = test_address("taken");
        serve(&address, Arc::new(Recorder::default())).unwrap();
        assert!(serve(&address, Arc::new(Recorder::default())).is_err());
        assert!(connect(&address).is_ok(), "the first one still listens");
    }

    #[test]
    fn nothing_listens_at_an_unused_address() {
        let address = test_address("unused");
        assert!(connect(&address).is_err());
        let client = Client::new(address.to_path_buf(), "Not running.");
        assert_eq!(client.terminals(), Err("Not running.".to_string()));
    }

    #[test]
    fn the_client_connects_when_kudari_listens() {
        let address = test_address("client");
        let client = Client::new(address.to_path_buf(), "Not running.");
        assert_eq!(client.terminals(), Err("Not running.".to_string()));
        let recorder = Arc::new(Recorder::default());
        serve(&address, Arc::clone(&recorder) as Arc<dyn Handler>).unwrap();
        assert_eq!(client.terminals(), Ok("[]".to_string()));
        assert_eq!(client.terminals(), Ok("[]".to_string()));
        assert_eq!(client.read_terminal(1, 2), Err("Not here.".to_string()));
        assert_eq!(recorder.wait_for(4).len(), 4, "one connection for all calls");
        assert_eq!(
            recorder.events().first().map(|event| event.starts_with("connected")),
            Some(true)
        );
    }

    #[test]
    fn the_address_belongs_to_the_user() {
        let address = address().unwrap();
        let name = address.file_name().unwrap().to_string_lossy().into_owned();
        assert!(name.starts_with("kudari-agents-"), "{name}");
        #[cfg(windows)]
        assert!(name.starts_with("kudari-agents-S-1-"), "{name}");
    }

    #[test]
    #[cfg(unix)]
    fn the_socket_is_for_the_user_alone_and_replaces_a_stale_one() {
        use std::os::unix::fs::PermissionsExt;

        let address = test_address("stale");
        drop(std::os::unix::net::UnixListener::bind(&*address).unwrap());
        // A child that another test starts holds the socket open as well, until it runs its
        // program.
        let start = Instant::now();
        while connect(&address).is_ok() && start.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(1));
        }
        serve(&address, Arc::new(Recorder::default())).unwrap();
        let mode = std::fs::metadata(&*address).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        assert!(connect(&address).is_ok());

        let file = test_address("file");
        std::fs::write(&*file, b"not a socket").unwrap();
        assert!(serve(&file, Arc::new(Recorder::default())).is_err());
        assert_eq!(std::fs::read(&*file).unwrap(), b"not a socket");
    }
}
