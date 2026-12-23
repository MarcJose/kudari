// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! The table of macOS: libproc and `sysctl` tell about a process, as macOS has no `/proc`.

use std::ffi::{OsString, c_char, c_int};
use std::mem::MaybeUninit;
use std::os::unix::ffi::OsStringExt;
use std::path::PathBuf;

use super::{Status, Table};

/// The most children of a process that a look finds: more than any shell has.
const MOST_CHILDREN: usize = 1024;

/// What libproc and `sysctl` tell.
#[derive(Default)]
pub struct Darwin;

/// What `PROC_PIDTBSDINFO` tells about process `pid`.
fn bsd_info(pid: i32) -> Option<libc::proc_bsdinfo> {
    info(pid, libc::PROC_PIDTBSDINFO)
}

/// The answer of `proc_pidinfo` of the kind `flavor` about process `pid`, where it gives all of
/// `T`.
fn info<T>(pid: i32, flavor: c_int) -> Option<T> {
    let mut info = MaybeUninit::<T>::zeroed();
    let size = c_int::try_from(size_of::<T>()).ok()?;
    // SAFETY: the buffer has `size` bytes, which the call fills or leaves as they are.
    let written = unsafe { libc::proc_pidinfo(pid, flavor, 0, info.as_mut_ptr().cast(), size) };
    // SAFETY: the call wrote all of `T`, a plain structure of numbers and characters of C.
    (written == size).then(|| unsafe { info.assume_init() })
}

/// The bytes in a buffer of characters of C, up to its first zero.
fn bytes(characters: &[c_char]) -> Vec<u8> {
    characters
        .iter()
        .take_while(|character| **character != 0)
        .map(|character| character.to_ne_bytes()[0])
        .collect()
}

impl Table for Darwin {
    fn status(&self, pid: i32) -> Option<Status> {
        let info = bsd_info(pid)?;
        Some(Status {
            runs: info.pbi_status != libc::SZOMB,
            parent: i32::try_from(info.pbi_ppid).ok()?,
            group: i32::try_from(info.pbi_pgid).ok()?,
        })
    }

    fn children(&self, pid: i32) -> Vec<i32> {
        let mut pids: Vec<libc::pid_t> = vec![0; MOST_CHILDREN];
        let Ok(size) = c_int::try_from(pids.len() * size_of::<libc::pid_t>()) else {
            return Vec::new();
        };
        // SAFETY: the buffer holds `size` bytes of process ids.
        let result = unsafe { libc::proc_listchildpids(pid, pids.as_mut_ptr().cast(), size) };
        if result < 0 {
            return Vec::new();
        }
        // Versions of macOS differ in whether they count ids or bytes; the buffer was all zero,
        // and no child has id 0.
        let mut children: Vec<i32> = pids.into_iter().filter(|child| *child > 0).collect();
        // macOS does not tell the order in which they started, but ids grow with the time.
        children.sort_unstable();
        children
    }

    fn working_directory(&self, pid: i32) -> Option<PathBuf> {
        let info: libc::proc_vnodepathinfo = info(pid, libc::PROC_PIDVNODEPATHINFO)?;
        let path = bytes(info.pvi_cdir.vip_path.as_flattened());
        (!path.is_empty()).then(|| PathBuf::from(OsString::from_vec(path)))
    }

    fn name(&self, pid: i32) -> Option<String> {
        let info = bsd_info(pid)?;
        // The name has up to 32 bytes, the command up to 16; a process may have none of the
        // first.
        let name = bytes(&info.pbi_name);
        let name = if name.is_empty() { bytes(&info.pbi_comm) } else { name };
        Some(String::from_utf8_lossy(&name).into_owned())
    }

    fn arguments(&self, pid: i32) -> Option<Vec<String>> {
        let mut most: c_int = 0;
        let mut length = size_of::<c_int>();
        let mut query = [libc::CTL_KERN, libc::KERN_ARGMAX];
        // SAFETY: `most` is a number of `length` bytes, and nothing is set.
        let asked = unsafe {
            libc::sysctl(
                query.as_mut_ptr(),
                2,
                (&raw mut most).cast(),
                &raw mut length,
                std::ptr::null_mut(),
                0,
            )
        };
        if asked != 0 {
            return None;
        }
        let mut buffer = vec![0_u8; usize::try_from(most).ok()?];
        let mut length = buffer.len();
        let mut query = [libc::CTL_KERN, libc::KERN_PROCARGS2, pid];
        // SAFETY: the buffer has `length` bytes, which the call fills up to the length it
        // gives back; nothing is set.
        let asked = unsafe {
            libc::sysctl(
                query.as_mut_ptr(),
                3,
                buffer.as_mut_ptr().cast(),
                &raw mut length,
                std::ptr::null_mut(),
                0,
            )
        };
        if asked != 0 {
            return None;
        }
        buffer.truncate(length);
        super::process_arguments(&buffer)
    }

    fn is_root(&self, pid: i32) -> bool {
        bsd_info(pid).is_some_and(|info| info.pbi_uid == 0)
    }

    fn executable(&self, pid: i32) -> Option<PathBuf> {
        let mut path = vec![0_u8; usize::try_from(libc::PROC_PIDPATHINFO_MAXSIZE).ok()?];
        let size = u32::try_from(path.len()).ok()?;
        // SAFETY: the buffer has `size` bytes.
        let length = unsafe { libc::proc_pidpath(pid, path.as_mut_ptr().cast(), size) };
        path.truncate(usize::try_from(length).ok().filter(|length| *length > 0)?);
        Some(PathBuf::from(OsString::from_vec(path)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn macos_tells_about_this_process() {
        let table = Darwin;
        let pid = i32::try_from(std::process::id()).unwrap();
        let status = table.status(pid).unwrap();
        assert!(status.runs);
        // SAFETY: plain queries of this process.
        assert_eq!(status.parent, unsafe { libc::getppid() });
        // SAFETY: as above.
        assert_eq!(status.group, unsafe { libc::getpgrp() });
        // The same places, also where a link leads there, as `/var` does to `/private/var`.
        let real = |path: Option<PathBuf>| path.and_then(|path| path.canonicalize().ok());
        assert_eq!(real(table.working_directory(pid)), real(std::env::current_dir().ok()));
        assert_eq!(real(table.executable(pid)), real(std::env::current_exe().ok()));
        let arguments = table.arguments(pid).unwrap();
        assert_eq!(arguments, std::env::args().collect::<Vec<_>>());
        let name = table.name(pid).unwrap();
        assert!(!name.is_empty());
        // SAFETY: as above.
        assert_eq!(table.is_root(pid), unsafe { libc::geteuid() } == 0);
        assert_eq!(table.status(-5), None);
        assert_eq!(table.name(-5), None);
    }

    #[test]
    fn the_children_of_a_process_are_found_in_the_order_they_started() {
        let mut first = std::process::Command::new("sleep").arg("5").spawn().unwrap();
        let mut second = std::process::Command::new("sleep").arg("5").spawn().unwrap();
        let pid = i32::try_from(std::process::id()).unwrap();
        let children = Darwin.children(pid);
        let ids = [first.id(), second.id()].map(|id| i32::try_from(id).unwrap());
        let found: Vec<i32> = children.into_iter().filter(|child| ids.contains(child)).collect();
        let _ = (first.kill(), second.kill(), first.wait(), second.wait());
        assert_eq!(found, ids);
        assert_eq!(Darwin.name(ids[0]), None, "the child has ended");
    }
}
